//! 只在 CPR 选取上游前切换请求模型。

mod continuation;
mod management;
mod mode;
mod settings;

use continuation::Modes;
use gateway_plugin_sdk::{
    ErrorCode, Manifest, PluginFault,
    client::{
        MiddlewareResponse, PluginBuilder, PluginSession, RequestCall, SessionConfig, SessionError,
    },
};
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
    let modes = Arc::new(Modes::default());
    let plugin = PluginBuilder::from_json(MANIFEST)?
        .middleware(move |call: RequestCall| route(call, shared.clone(), modes.clone()))?
        .management(management::registration(), move |call| {
            management::handle(call, settings.clone())
        })?
        .build()?;
    session.run(plugin).await?;
    Ok(())
}

async fn route(
    mut call: RequestCall,
    settings: Arc<Settings>,
    modes: Arc<Modes>,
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
    let Some(models) = snapshot.models.clone() else {
        return call.next.run(call.request).await;
    };
    let client = head.client_key_id.clone();
    let responses = head.protocol == "openai";
    let protocol = head.protocol.clone();
    let wire = std::mem::take(&mut call.request.body);
    // 大请求的解析和序列化不阻塞 RPC 会话。相同模型直接沿用原始正文。
    let history = modes.clone();
    let owner = client.clone();
    let (wire, change, plan) = tokio::task::spawn_blocking(move || {
        let Ok(mut body) = serde_json::from_slice::<Value>(&wire) else {
            return (wire, None, None);
        };
        let Some(original) = body["model"].as_str() else {
            return (wire, None, None);
        };
        let plan = mode::detect(&body, &protocol)
            .or_else(|| {
                if !responses {
                    return None;
                }
                history.previous(&owner, body["previous_response_id"].as_str()?)
            })
            .unwrap_or(false);
        let target = if plan { &models.plan } else { &models.non_plan };
        if original == target {
            return (wire, None, Some(plan));
        }
        body["model"] = Value::String(target.clone());
        (wire, Some(serde_json::to_vec(&body)), Some(plan))
    })
    .await
    .map_err(|_| fault())?;
    match change {
        Some(new) => call.request.replace_body(new.map_err(|_| fault())?),
        None => call.request.body = wire,
    }
    let mut response = call.next.run(call.request).await?;
    if responses
        && let Some(plan) = plan
        && (200..300).contains(&response.status)
        && response.body.framing().is_some()
    {
        response.body = response
            .body
            .inspect_frames(move |frame| modes.observe(&client, &frame.payload, plan))?;
    }
    Ok(response)
}

fn fault() -> PluginFault {
    PluginFault::new(ErrorCode::Fault, "Unable to route the model request.")
}
