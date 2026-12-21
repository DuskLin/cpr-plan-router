//! 按当前模式检查入口模型，仅在命中范围外回退策略时改写模型

mod continuation;
mod history;
mod management;
mod mode;
mod settings;

use continuation::Modes;
use gateway_plugin_sdk::{
    ErrorCode, Manifest, PluginFault, Stage,
    client::{
        MiddlewareInput, MiddlewareResponse, PluginBuilder, PluginCall, PluginSession, RequestCall,
        SessionConfig, SessionError, methods,
    },
};
use history::{Decision, History};
use serde_json::Value;
use settings::{Models, Settings};
use std::sync::Arc;

const MANIFEST: &[u8] = include_bytes!("../plugin.json");

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::os::fd::AsFd;
    use tokio::net::unix::pipe::{Receiver, Sender};

    // CPR 使用匿名管道，直接等待管道就绪，避免每次读写都往返阻塞线程池
    let input = Receiver::from_owned_fd(std::io::stdin().as_fd().try_clone_to_owned()?)?;
    let output = Sender::from_owned_fd(std::io::stdout().as_fd().try_clone_to_owned()?)?;
    let session = PluginSession::accept(
        tokio::io::BufReader::with_capacity(16 * 1024, input),
        tokio::io::BufWriter::with_capacity(16 * 1024, output),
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
        .middleware(move |call: RoutingCall| {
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

// 正文单独持有，SDK 仍负责校验调用身份、挂载点和 next 的单次消费
// 未替换时由宿主保留原文，避免 RequestCall 为比较修改再复制一份正文
struct RoutingCall {
    call: RequestCall,
    wire: Vec<u8>,
}

impl MiddlewareInput for RoutingCall {
    type Output = MiddlewareResponse;

    fn accepts(stage: Stage) -> bool {
        stage == Stage::Request
    }

    fn decode(mut input: PluginCall) -> Result<Self, PluginFault> {
        let wire = std::mem::take(&mut input.payload);
        let call = RequestCall::try_from(input)?;
        Ok(Self { call, wire })
    }
}

struct Routing {
    decision: Decision,
    replacement: Option<Vec<u8>>,
}

fn decide(
    mut wire: Vec<u8>,
    models: &Models,
    protocol: &str,
    history: Option<&(Arc<Modes>, String)>,
) -> Result<Option<Routing>, PluginFault> {
    let Some(body) = mode::Request::parse(&wire, protocol) else {
        return Ok(None);
    };
    let Some(original) = body.model() else {
        return Ok(None);
    };
    let (explicit, effort) = body.inspect(protocol);
    let plan = explicit
        .or_else(|| {
            let (modes, owner) = history?;
            modes.previous(owner, &body.previous_id()?)
        })
        .unwrap_or(false);
    let (action, target) = models.resolve(plan, &original);
    let decision = Decision {
        plan,
        action,
        requested: original.chars().take(256).collect(),
        routed: target.unwrap_or(&original).chars().take(256).collect(),
        effort,
    };
    let replacement = if let Some(target) = target {
        let range = body.model_range(&wire).ok_or_else(fault)?;
        let encoded = serde_json::to_vec(target).map_err(|_| fault())?;
        // 复用收到的缓冲区，跨容量边界时只申请差额
        wire.try_reserve_exact(encoded.len().saturating_sub(range.len()))
            .map_err(|_| fault())?;
        wire.splice(range, encoded);
        Some(wire)
    } else {
        None
    };
    Ok(Some(Routing {
        decision,
        replacement,
    }))
}

async fn route(
    RoutingCall { mut call, wire }: RoutingCall,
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
        drop(wire);
        return call.next.run(call.request).await;
    }
    let snapshot = settings.read(&call.host, false).await?;
    // 在读取模式、记录续接或改写正文之前先核对宿主认证的 Key ID
    if !snapshot
        .models
        .as_ref()
        .is_some_and(|m| m.applies_to(&head.client_key_id))
    {
        drop(wire);
        return call.next.run(call.request).await;
    }
    let continuation = modes
        .filter(|_| head.protocol == "openai")
        .map(|modes| (modes, head.client_key_id.clone()));
    let protocol = head.protocol.clone();
    let history = continuation.clone();
    let small = wire.len() <= 32 * 1024;
    let resolve = move || {
        let models = snapshot.models.as_ref().ok_or_else(fault)?;
        decide(wire, models, &protocol, history.as_ref())
    };
    // 小请求省掉线程切换，大请求移出 RPC 事件循环
    let result = if small {
        resolve()?
    } else {
        tokio::task::spawn_blocking(resolve)
            .await
            .map_err(|_| fault())??
    };
    let Some(Routing {
        decision,
        replacement,
    }) = result
    else {
        return call.next.run(call.request).await;
    };
    let plan = decision.plan;
    records.start(head, decision);
    if let Some(bytes) = replacement {
        call.request.replace_body(bytes);
    }
    // 未读的响应句柄能由宿主直接交付，逐帧观察会让整个响应事件受 RPC 窗口限制
    let Some((modes, client)) = continuation else {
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
