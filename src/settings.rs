//! 未保存时透传，页面与请求使用同一份快照，写入成功后再生效

use gateway_plugin_sdk::{
    ErrorCode, PluginFault,
    call::host::{
        STATE_GET, STATE_PUT, StateGetResult, StateMigrationChange, StateMigrationRequest,
        StateMigrationResult, StatePutRequest, StatePutResult,
    },
    client::{HostClient, SessionError, TypedCall, TypedReply},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{collections::HashSet, sync::Arc};
use tokio::sync::RwLock;

const NAMESPACE: &str = "models";
const KEY: &str = "targets";

#[derive(Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
enum Outside {
    Pass {},
    Fallback { model: String },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    allowed: Vec<String>,
    outside: Outside,
}

fn valid_ids(ids: &[String]) -> bool {
    let mut seen = HashSet::new();
    ids.len() <= 256
        && ids.iter().all(|id| {
            !id.is_empty()
                && id.trim() == id
                && id.len() <= 256
                && !id.chars().any(char::is_control)
                && seen.insert(id)
        })
}

impl Policy {
    fn validate(&self) -> Result<(), &'static str> {
        if !valid_ids(&self.allowed) {
            return Err("请检查模型 ID，每种模式最多选择 256 个不同的模型");
        }
        if let Outside::Fallback { model } = &self.outside
            && !self.allowed.contains(model)
        {
            return Err("回退模型必须在当前模式的模型范围内");
        }
        Ok(())
    }

    fn fixed(model: String) -> Self {
        Self {
            allowed: vec![model.clone()],
            outside: Outside::Fallback { model },
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Models {
    // 仅明确提交 null 才代表全部 Key，省略字段也不能意外扩大范围
    #[serde(deserialize_with = "Deserialize::deserialize")]
    client_key_ids: Option<Vec<String>>,
    plan: Policy,
    non_plan: Policy,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Allowed,
    Pass,
    Fallback,
}

impl Models {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self
            .client_key_ids
            .as_ref()
            .is_some_and(|ids| ids.is_empty() || !valid_ids(ids))
        {
            return Err("请选择 1 至 256 个不同的 Client Key，或明确勾选全部 Key");
        }
        self.plan.validate()?;
        self.non_plan.validate()
    }

    pub fn applies_to(&self, client: &str) -> bool {
        self.client_key_ids
            .as_ref()
            .is_none_or(|keys| keys.iter().any(|id| id == client))
    }

    pub fn resolve(&self, plan: bool, requested: &str) -> (Action, Option<&str>) {
        let policy = if plan { &self.plan } else { &self.non_plan };
        if policy.allowed.iter().any(|id| id == requested) {
            return (Action::Allowed, None);
        }
        match &policy.outside {
            Outside::Pass {} => (Action::Pass, None),
            Outside::Fallback { model } => (Action::Fallback, Some(model)),
        }
    }
}

// 旧版会把所有请求改为固定模型，迁移后只有该模型在范围内，其他请求仍回退到它
pub async fn migrate(
    call: TypedCall<StateMigrationRequest>,
) -> Result<TypedReply<StateMigrationResult>, PluginFault> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Fixed {
        plan: String,
        non_plan: String,
    }
    let request = call.request;
    if request.namespace != NAMESPACE
        || request.from_schema_version != 1
        || request.to_schema_version != 2
    {
        return Err(invalid());
    }
    let mut changes = Vec::with_capacity(request.records.len());
    for record in request.records {
        if record.key != KEY {
            return Err(invalid());
        }
        let old: Fixed = serde_json::from_value(record.value).map_err(|_| invalid())?;
        let models = Models {
            // v0.1.0 只使用宿主的 request 绑定，升级后保持原有范围
            client_key_ids: None,
            plan: Policy::fixed(old.plan),
            non_plan: Policy::fixed(old.non_plan),
        };
        models.validate().map_err(|_| invalid())?;
        changes.push(StateMigrationChange::Replace {
            key: record.key,
            value: serde_json::to_value(models).map_err(|_| invalid())?,
        });
    }
    Ok(TypedReply::new(StateMigrationResult { changes }))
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
            Some(record) if record.schema_version == 2 => {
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
        // 提交中断或版本冲突时，让下一次读取重新向宿主获取最新值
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
