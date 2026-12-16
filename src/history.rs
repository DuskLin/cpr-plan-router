//! 插件私有请求记录，只关联命中规则的请求，不保存正文、认证头或响应内容

mod store;

use crate::settings::Action;
use gateway_plugin_sdk::{
    PluginFault,
    call::{
        middleware::MiddlewareRequestHead,
        observation::{Event, RequestOutcome},
    },
    client::{Empty, TypedCall, TypedReply},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, SyncSender, TrySendError},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::oneshot;

const RETENTION_MS: i64 = 30 * 24 * 60 * 60 * 1000;
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Decision {
    pub plan: bool,
    pub action: Action,
    pub requested: String,
    pub routed: String,
    pub effort: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Outcome {
    status: RequestOutcome,
    code: Option<u16>,
    upstream: Option<String>,
    input: Option<u64>,
    output: Option<u64>,
    latency_ms: Option<u64>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    id: String,
    client_key_id: String,
    started_at: i64,
    endpoint: String,
    decision: Decision,
    outcome: Option<Outcome>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Query {
    page: u32,
    page_size: u16,
    plan: Option<bool>,
    client_key_id: Option<String>,
    #[serde(default)]
    search: String,
}
impl Query {
    pub fn valid(&self) -> bool {
        self.page > 0
            && (1..=100).contains(&self.page_size)
            && self.search.len() <= 256
            && self
                .client_key_id
                .as_ref()
                .is_none_or(|id| !id.is_empty() && id.len() <= 256)
    }
}

enum Job {
    Shutdown(oneshot::Sender<()>),
    Start(Row),
    Finish {
        id: String,
        client: String,
        outcome: Outcome,
    },
    List(Query, oneshot::Sender<Result<Value, ()>>),
}

pub struct History {
    tx: SyncSender<Job>,
    dropped: Arc<AtomicU64>,
}

impl History {
    pub fn new(instance: &str) -> Self {
        let (tx, rx) = mpsc::sync_channel(4096);
        let dropped = Arc::new(AtomicU64::new(0));
        let errors = dropped.clone();
        let instance = instance.to_owned();
        // 模型调用不等待磁盘，工作线程不可用时向管理页报告，不能影响上游请求
        let _ = std::thread::Builder::new()
            .name("plan-history".into())
            .spawn(move || store::run(rx, &instance, &errors));
        Self { tx, dropped }
    }

    fn enqueue(&self, job: Job) {
        if self.tx.try_send(job).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    // 正常停机时让已接收的写入按序完成，同时限制磁盘异常时的退出等待
    pub async fn shutdown(&self) {
        let (tx, rx) = oneshot::channel();
        let mut stop = Job::Shutdown(tx);
        let _ = tokio::time::timeout(Duration::from_secs(3), async {
            while let Err(TrySendError::Full(job)) = self.tx.try_send(stop) {
                stop = job;
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            let _ = rx.await;
        })
        .await;
    }

    pub fn start(&self, head: &MiddlewareRequestHead, decision: Decision) {
        self.enqueue(Job::Start(Row {
            id: head.request_id.clone(),
            client_key_id: head.client_key_id.clone(),
            started_at: now(),
            endpoint: head.endpoint.clone(),
            decision,
            outcome: None,
        }));
    }

    pub async fn observe(&self, call: TypedCall<Event>) -> Result<TypedReply<Empty>, PluginFault> {
        if let Event::RequestCompleted(event) = call.request
            && let Some(client) = event.client_key_id
        {
            let outcome = Outcome {
                status: event.terminal.outcome,
                code: event.terminal.client_status_code,
                upstream: event
                    .upstream_model
                    .as_ref()
                    .map(|s| s.chars().take(256).collect()),
                input: event.usage.input_tokens,
                output: event.usage.output_tokens,
                latency_ms: event.usage.timings.as_ref().and_then(|t| t.latency_ms),
            };
            self.enqueue(Job::Finish {
                id: event.request_id,
                client,
                outcome,
            });
        }
        Ok(TypedReply::new(Empty {}))
    }

    pub async fn list(&self, query: Query) -> Result<Value, ()> {
        let (tx, rx) = oneshot::channel();
        self.tx.try_send(Job::List(query, tx)).map_err(|_| ())?;
        rx.await.map_err(|_| ())?
    }
}
