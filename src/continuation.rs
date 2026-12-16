//! Responses 增量续接可能没有模式标记。仅按 Client Key 和响应 ID 记住模式，不缓存消息内容。

use serde_json::Value;
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

const TTL: Duration = Duration::from_secs(3600);
const CAPACITY: usize = 4096;
type Key = (String, String);

#[derive(Default)]
pub struct Modes(Mutex<HashMap<Key, (Instant, bool)>>);

impl Modes {
    pub fn previous(&self, client: &str, id: &str) -> Option<bool> {
        let map = self.0.lock().ok()?;
        let (at, plan) = map.get(&(client.into(), id.into()))?;
        (at.elapsed() < TTL).then_some(*plan)
    }
    pub fn observe(&self, client: &str, payload: &[u8], plan: bool) {
        let Some(id) = completed_id(payload) else {
            return;
        };
        if let Ok(mut map) = self.0.lock() {
            if map.len() >= CAPACITY
                && let Some(old) = map.iter().min_by_key(|(_, v)| v.0).map(|(k, _)| k.clone())
            {
                map.remove(&old);
            }
            map.insert((client.into(), id), (Instant::now(), plan));
        }
    }
}

fn completed_id(payload: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(payload).ok()?.trim();
    let data = if text.starts_with('{') {
        text
    } else {
        text.lines().find_map(|s| s.strip_prefix("data:"))?.trim()
    };
    if !data.contains("\"id\"") {
        return None;
    }
    let value: Value = serde_json::from_str(data).ok()?;
    let response = match value["type"].as_str() {
        Some("response.completed" | "response.incomplete") => &value["response"],
        None if value["object"] == "response" => &value,
        _ => return None,
    };
    response["id"]
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 512)
        .map(str::to_owned)
}
