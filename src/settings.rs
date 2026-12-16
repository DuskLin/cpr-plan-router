//! 未保存时透传。页面与请求使用同一份快照，写入成功后再生效。

use gateway_plugin_sdk::{
    ErrorCode, PluginFault,
    call::host::{STATE_GET, STATE_PUT, StateGetResult, StatePutRequest, StatePutResult},
    client::{HostClient, SessionError},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;
use tokio::sync::RwLock;

const NAMESPACE: &str = "models";
const KEY: &str = "targets";

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Models {
    pub plan: String,
    pub non_plan: String,
}
impl Models {
    pub fn validate(&self) -> Result<(), &'static str> {
        for id in [&self.plan, &self.non_plan] {
            if id.is_empty()
                || id.trim() != id
                || id.len() > 256
                || id.chars().any(char::is_control)
            {
                return Err("请为两种模式分别选择有效的模型 ID");
            }
        }
        if self.plan == self.non_plan {
            return Err("Plan 和非 Plan 请选择不同的模型");
        }
        Ok(())
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub version: Option<u64>,
    pub models: Option<Models>,
}

#[derive(Default)]
pub struct Settings(RwLock<Option<Arc<Snapshot>>>);

fn invalid() -> PluginFault {
    PluginFault::new(ErrorCode::Fault, "Invalid model selection.")
}

impl Settings {
    pub async fn read(
        &self,
        host: &HostClient,
        refresh: bool,
    ) -> Result<Arc<Snapshot>, PluginFault> {
        if !refresh && let Some(s) = self.0.read().await.as_ref() {
            return Ok(s.clone());
        }
        let mut current = self.0.write().await;
        if !refresh && let Some(s) = current.as_ref() {
            return Ok(s.clone());
        }
        let reply = host
            .call(STATE_GET, json!({"namespace":NAMESPACE,"key":KEY}), vec![])
            .await
            .map_err(SessionError::into_plugin_fault)?;
        let record: StateGetResult = serde_json::from_value(reply.result).map_err(|_| invalid())?;
        let value = match record.record {
            None => Snapshot::default(),
            Some(record) if record.schema_version == 1 => {
                let models: Models = serde_json::from_value(record.value).map_err(|_| invalid())?;
                models.validate().map_err(|_| invalid())?;
                Snapshot {
                    version: Some(record.version),
                    models: Some(models),
                }
            }
            _ => return Err(invalid()),
        };
        let snapshot = Arc::new(value);
        *current = Some(snapshot.clone());
        Ok(snapshot)
    }

    pub async fn save(
        &self,
        host: &HostClient,
        models: Models,
        version: Option<u64>,
    ) -> Result<Arc<Snapshot>, PluginFault> {
        let request = StatePutRequest {
            namespace: NAMESPACE.into(),
            key: KEY.into(),
            expected_version: version,
            value: serde_json::to_value(&models).map_err(|_| invalid())?,
        };
        let mut current = self.0.write().await;
        // 提交中断或版本冲突时，让下一次读取重新向宿主获取最新值。
        *current = None;
        let reply = host
            .call(
                STATE_PUT,
                serde_json::to_value(request).map_err(|_| invalid())?,
                vec![],
            )
            .await
            .map_err(SessionError::into_plugin_fault)?;
        let result: StatePutResult = serde_json::from_value(reply.result).map_err(|_| invalid())?;
        let snapshot = Arc::new(Snapshot {
            version: Some(result.version),
            models: Some(models),
        });
        *current = Some(snapshot.clone());
        Ok(snapshot)
    }
}
