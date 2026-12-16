//! 模型选择页面使用的宿主桥接口

mod catalog;

use crate::history::History;
use crate::settings::{Settings, Snapshot};
use gateway_plugin_sdk::{
    ErrorCode, PluginFault,
    call::management::{
        ManagementPage, ManagementRegistration, ManagementRequest, ManagementResource,
        ManagementResponse, ManagementRoute,
    },
    client::{TypedCall, TypedReply},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

const JSON: &str = "application/json";

pub fn registration() -> ManagementRegistration {
    let routes = [
        ("GET", "api/settings"),
        ("POST", "api/settings"),
        ("GET", "api/keys"),
        ("POST", "api/records"),
        ("GET", "api/accounts"),
        ("POST", "api/catalog"),
    ]
    .into_iter()
    .map(|(method, path)| ManagementRoute {
        path: path.into(),
        method: method.into(),
        request_content_types: if method == "GET" {
            vec![]
        } else {
            vec![JSON.into()]
        },
        response_content_types: vec![JSON.into()],
    })
    .collect();
    ManagementRegistration {
        routes,
        resources: ["web/index.html", "web/app.js", "web/app.css"]
            .into_iter()
            .map(|path| ManagementResource {
                path: path.into(),
                public: false,
            })
            .collect(),
        pages: vec![ManagementPage {
            id: "routing".into(),
            title: "Plan 模式路由".into(),
            description: Some(
                "按 Client Key 配置 Plan 和非 Plan 的模型范围，查看请求记录和近 30 天统计".into(),
            ),
            entry: "web/index.html".into(),
            icon: None,
        }],
        callbacks: vec![],
    }
}

type ApiError = (u16, &'static str);
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Selection {
    account_id: String,
}

fn state_error(error: PluginFault) -> ApiError {
    match error.code {
        ErrorCode::Conflict => (409, "其他页面已更改模型，请重新加载后再保存"),
        ErrorCode::Capacity => (400, "模型设置过大，请减少所选模型"),
        _ => (502, "无法确认路由设置，请重新加载"),
    }
}

pub async fn handle(
    call: TypedCall<ManagementRequest>,
    settings: Arc<Settings>,
    records: Arc<History>,
) -> Result<TypedReply<ManagementResponse>, PluginFault> {
    let (status, body) = match route(call, &settings, &records).await {
        Ok(data) => (200, data),
        Err((status, msg)) => (status, json!({"error":{"message":msg}})),
    };
    let payload = serde_json::to_vec(&body)
        .map_err(|_| PluginFault::new(ErrorCode::Fault, "无法编码页面数据"))?;
    Ok(TypedReply::new(ManagementResponse {
        status,
        content_type: JSON.into(),
        headers: vec![],
    })
    .with_payload(payload))
}
async fn route(
    call: TypedCall<ManagementRequest>,
    settings: &Settings,
    records: &History,
) -> Result<Value, ApiError> {
    let request = &call.request;
    if !request.query.is_empty()
        || call.payload.len() > 256 * 1024
        || (request.method == "GET" && !call.payload.is_empty())
    {
        return Err((400, "管理请求格式无效或超出大小限制"));
    }
    match (request.method.as_str(), request.path.as_str()) {
        ("POST", "api/records") => {
            let query: crate::history::Query =
                serde_json::from_slice(&call.payload).map_err(|_| (400, "请求记录筛选条件无效"))?;
            if !query.valid() {
                return Err((400, "分页或筛选条件无效"));
            }
            records.list(query).await.map_err(|_| {
                (
                    503,
                    "请求记录暂不可用，请检查插件数据目录的写入权限和磁盘空间",
                )
            })
        }
        ("GET", "api/keys") => catalog::keys(&call.host).await,
        ("GET", "api/accounts") => catalog::accounts(&call.host).await,
        ("POST", "api/catalog") => {
            let selection: Selection =
                serde_json::from_slice(&call.payload).map_err(|_| (400, "请选择目录账号"))?;
            catalog::models(&call.host, &selection.account_id).await
        }
        ("GET", "api/settings") | ("POST", "api/settings") => {
            let snapshot = if request.method == "GET" {
                settings.read(&call.host, true).await
            } else {
                let draft: Snapshot =
                    serde_json::from_slice(&call.payload).map_err(|_| (400, "模型设置格式无效"))?;
                let models = draft.models.ok_or((400, "请设置两种模式的模型范围"))?;
                models.validate().map_err(|msg| (400, msg))?;
                settings.save(&call.host, models, draft.version).await
            }
            .map_err(state_error)?;
            serde_json::to_value(snapshot.as_ref()).map_err(|_| (500, "无法读取模型设置"))
        }
        _ => Err((404, "未找到管理接口")),
    }
}
