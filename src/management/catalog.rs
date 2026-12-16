//! 通过宿主管理 API 读取候选模型 ID，不参与运行时账号选择

use super::ApiError;
use gateway_plugin_sdk::{
    call::{data::AccountFactsQuery, host, middleware::http::Version},
    client::{HostClient, HttpBody, HttpFrame, HttpRequest},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Account {
    id: String,
    name: String,
    provider: String,
}

async fn available(host: &HostClient) -> Result<Vec<Account>, ApiError> {
    let mut cursor = None;
    let mut result = Vec::new();
    loop {
        let page = host
            .account_facts(AccountFactsQuery {
                provider_id: None,
                cursor,
                limit: 200,
            })
            .await
            .map_err(|_| (502, "无法读取账号，请重试"))?;
        result.extend(
            page.accounts
                .into_iter()
                .filter(|a| a.enabled)
                .map(|a| Account {
                    id: a.account_id,
                    name: a.name,
                    provider: a.provider_id,
                }),
        );
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    Ok(result)
}

pub async fn accounts(host: &HostClient) -> Result<Value, ApiError> {
    let mut list = available(host).await?;
    list.sort_by_key(|a| a.provider != "openai");
    Ok(json!({"accounts":list}))
}

async fn admin_models(host: &HostClient, account: &str) -> Option<Vec<Value>> {
    let encoded: String = url::form_urlencoded::byte_serialize(account.as_bytes()).collect();
    let request = HttpRequest {
        method: "GET".into(),
        uri: format!("/api/admin/accounts/models?accountId={encoded}"),
        settings: Value::Null,
        version: Version::Http11,
        headers: vec![],
        timeout_ms: Some(15000),
        body: HttpBody::empty(),
    };
    let mut response = host.dispatch_http(request).await.ok()?;
    if response.status != 200 {
        let _ = response.body.close().await;
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(frame) = response.body.read().await.ok()? {
        if let HttpFrame::Data(chunk) = frame {
            if bytes.len() + chunk.len() > 16 * 1024 * 1024 {
                let _ = response.body.close().await;
                return None;
            }
            bytes.extend(chunk);
        }
    }
    let mut body: Value = serde_json::from_slice(&bytes).ok()?;
    if body["code"] != 200 {
        return None;
    }
    match body.pointer_mut("/data/models")?.take() {
        Value::Array(rows) => Some(rows),
        _ => None,
    }
}

pub async fn models(host: &HostClient, account: &str) -> Result<Value, ApiError> {
    if !available(host).await?.iter().any(|a| a.id == account) {
        return Err((400, "目录账号已停用或不存在"));
    }
    let rows = admin_models(host, account)
        .await
        .ok_or((502, "无法读取账号目录，仍可直接输入模型 ID"))?;
    let ids: BTreeSet<_> = rows
        .iter()
        .filter_map(|row| row["id"].as_str())
        .filter(|id| {
            !id.is_empty()
                && id.len() <= 256
                && id.trim() == *id
                && !id.chars().any(char::is_control)
        })
        .collect();
    Ok(json!({"models":ids}))
}

// Key 目录仅包含 ID、显示名称和启用状态
pub async fn keys(client: &HostClient) -> Result<Value, ApiError> {
    let mut cursor = None;
    let mut keys = Vec::new();
    loop {
        let response = client
            .call(
                host::KEYS_LIST,
                json!({"cursor":cursor,"limit":100}),
                vec![],
            )
            .await
            .map_err(|_| (502, "无法读取 Client Key"))?;
        let page: host::KeyListResult =
            serde_json::from_value(response.result).map_err(|_| (502, "Client Key 列表无效"))?;
        keys.extend(page.keys);
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    Ok(json!({"keys":keys}))
}
