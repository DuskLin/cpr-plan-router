//! 按当前模式检查入口模型，仅在命中范围外回退策略时改写模型

mod continuation;
mod history;
mod management;
mod mode;
mod settings;

use continuation::Modes;
use gateway_plugin_sdk::{
    ErrorCode, Manifest, PluginFault,
    client::{
        MiddlewareResponse, PluginBuilder, PluginSession, RequestCall, SessionConfig, SessionError,
        methods,
    },
};
use history::{Decision, History};
use serde_json::Value;
use settings::Settings;
use std::sync::Arc;

const MANIFEST: &[u8] = include_bytes!("../plugin.json");

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let session = PluginSession::accept(
        tokio::io::stdin(),
        tokio::io::stdout(),
        SessionConfig::default(),
    )
    .await?;
    let hello = session.handshake();
    let manifest = Manifest::from_author_slice(MANIFEST)?;
    if hello.plugin_id != manifest.plugin_id()? || hello.contributes != manifest.contributes {
        return Err(SessionError::Handshake.into());
    }
    let settings = Arc::new(Settings::default());
    let shared = settings.clone();
    // 缺少配置的旧实例也走透传路径，只有显式开启时才分配续接缓存
    let modes = (hello.configuration.get("observeResponseIds") == Some(&Value::Bool(true)))
        .then(|| Arc::new(Modes::default()));
    let records = Arc::new(History::new(&hello.instance_id));
    let shutdown = records.clone();
    let observed = records.clone();
    let routing = records.clone();
    let plugin = PluginBuilder::from_json(MANIFEST)?
        .on(methods::STATE_MIGRATE, settings::migrate)?
        .on(methods::OBSERVE, move |call| {
            let records = observed.clone();
            async move { records.observe(call).await }
        })?
        .middleware(move |call: RequestCall| {
            route(call, shared.clone(), modes.clone(), routing.clone())
        })?
        .management(management::registration(), move |call| {
            management::handle(call, settings.clone(), records.clone())
        })?
        .build()?;
    let result = session.run(plugin).await;
    shutdown.shutdown().await;
    result?;
    Ok(())
}

async fn route(
    mut call: RequestCall,
    settings: Arc<Settings>,
    modes: Option<Arc<Modes>>,
    records: Arc<History>,
) -> Result<MiddlewareResponse, PluginFault> {
    let head = &call.request.head;
    if head.operation != "generate"
        || !matches!(
            head.endpoint.as_str(),
            "/v1/responses" | "/v1/messages" | "/v1/chat/completions"
        )
    {
        return call.next.run(call.request).await;
    }
    let snapshot = settings.read(&call.host, false).await?;
    // 在读取模式、记录续接或改写正文之前先核对宿主认证的 Key ID
    if !snapshot
        .models
        .as_ref()
        .is_some_and(|m| m.applies_to(&head.client_key_id))
    {
        return call.next.run(call.request).await;
    }
    let continuation = modes
        .filter(|_| head.protocol == "openai")
        .map(|modes| (modes, head.client_key_id.clone()));
    let protocol = head.protocol.clone();
    let wire = std::mem::take(&mut call.request.body);
    // 大请求的解析和序列化不阻塞 RPC 会话，范围内及放行请求都沿用原始正文
    let history = continuation.clone();
    let (wire, change, decision) = tokio::task::spawn_blocking(move || {
        let Ok(mut body) = serde_json::from_slice::<Value>(&wire) else {
            return (wire, None, None);
        };
        let Some(original) = body["model"].as_str() else {
            return (wire, None, None);
        };
        let plan = mode::detect(&body, &protocol)
            .or_else(|| {
                let (modes, owner) = history.as_ref()?;
                modes.previous(owner, body["previous_response_id"].as_str()?)
            })
            .unwrap_or(false);
        let Some(models) = snapshot.models.as_ref() else {
            return (wire, None, None);
        };
        let (action, target) = models.resolve(plan, original);
        let decision = Decision {
            plan,
            action,
            requested: original.chars().take(256).collect(),
            routed: target.unwrap_or(original).chars().take(256).collect(),
            effort: mode::effort(&body, &protocol),
        };
        let Some(target) = target else {
            return (wire, None, Some(decision));
        };
        body["model"] = Value::String(target.to_owned());
        (Vec::new(), Some(serde_json::to_vec(&body)), Some(decision))
    })
    .await
    .map_err(|_| fault())?;
    let plan = decision.map(|d| {
        let plan = d.plan;
        records.start(head, d);
        plan
    });
    match change {
        Some(new) => call.request.replace_body(new.map_err(|_| fault())?),
        None => call.request.body = wire,
    }
    // 未读的响应句柄能由宿主直接交付，逐帧观察会让整个响应事件受 RPC 窗口限制
    let (Some((modes, client)), Some(plan)) = (continuation, plan) else {
        return call.next.run(call.request).await;
    };
    let mut response = call.next.run(call.request).await?;
    if (200..300).contains(&response.status) && response.body.framing().is_some() {
        response.body = response
            .body
            .inspect_frames(move |frame| modes.observe(&client, &frame.payload, plan))?;
    }
    Ok(response)
}

fn fault() -> PluginFault {
    PluginFault::new(ErrorCode::Fault, "Unable to route the model request.")
}
