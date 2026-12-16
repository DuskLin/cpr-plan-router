//! 通过真实插件子进程和 SDK 帧模拟宿主回调，检查路由与流式返回

use gateway_plugin_sdk::{
    CallContext, Frame, Handshake, Manifest, Message, PROTOCOL_VERSION, Stage,
    call::middleware::MiddlewareBodyFrame,
    client::{read_frame, write_frame},
};
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

struct Peer {
    _child: Child,
    tx: ChildStdin,
    rx: ChildStdout,
    id: u64,
    state: Option<Value>,
}

impl Peer {
    async fn start() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_plan-router"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut p = Self {
            tx: child.stdin.take().unwrap(),
            rx: child.stdout.take().unwrap(),
            _child: child,
            id: 1,
            state: None,
        };
        let manifest = Manifest::from_author_slice(include_bytes!("../plugin.json")).unwrap();
        let handshake = Handshake {
            protocol_version: PROTOCOL_VERSION,
            artifact_sha256: "a".repeat(64),
            plugin_id: manifest.plugin_id().unwrap(),
            instance_id: "test".into(),
            generation: 1,
            incarnation: "test".into(),
            configuration: json!({}),
            contributes: manifest.contributes,
        };
        p.send(Message::Hello { handshake }, vec![]).await;
        assert!(matches!(p.recv().await.message, Message::Ready { .. }));
        p.call(Stage::Registration, json!({}), vec![]).await;
        let Message::Result { result, .. } = p.recv().await.message else {
            panic!("注册失败")
        };
        assert_eq!(result["contributes"]["middleware"]["version"], 6);
        assert_eq!(result["contributes"]["management"]["version"], 2);
        p
    }

    async fn send(&mut self, message: Message, payload: Vec<u8>) {
        write_frame(&mut self.tx, &Frame { message, payload })
            .await
            .unwrap()
    }
    async fn recv(&mut self) -> Frame {
        loop {
            let frame = tokio::time::timeout(Duration::from_secs(15), read_frame(&mut self.rx))
                .await
                .unwrap()
                .unwrap();
            match frame.message {
                Message::Suspend { .. } | Message::CallbackConsumed { .. } => continue,
                Message::Callback {
                    id,
                    ref method,
                    ref params,
                    ..
                } if method == "host.state.get" => {
                    assert_eq!(params, &json!({"namespace":"models","key":"targets"}));
                    self.reply(id, json!({"record":self.state}), vec![]).await;
                }
                Message::Resume { id, epoch } => {
                    self.send(Message::Resumed { id, epoch }, vec![]).await
                }
                _ => return frame,
            }
        }
    }
    async fn call(&mut self, stage: Stage, params: Value, payload: Vec<u8>) -> u64 {
        let id = self.id;
        self.id += 2;
        let register = stage == Stage::Registration;
        let context = CallContext {
            call_id: id,
            instance_id: "test".into(),
            generation: 1,
            incarnation: "test".into(),
            stage,
            timeout_ms: if register { 5000 } else { 30000 },
            resource_stream: matches!(stage, Stage::Request | Stage::Attempt),
            resource_scope_id: format!("scope-{id}"),
            request_id: Some("request".into()),
            attempt_id: None,
            account_id: None,
            credential_revision: None,
            request: None,
        };
        let method = match stage {
            Stage::Registration => "plugin.register",
            Stage::Management => "management.handle",
            Stage::Configuration => "plugin.state.migrate",
            _ => "middleware.handle",
        };
        self.send(
            Message::Call {
                id,
                method: method.into(),
                context,
                params,
            },
            payload,
        )
        .await;
        if matches!(stage, Stage::Request | Stage::Attempt) {
            self.send(
                Message::Credit {
                    id,
                    bytes: 1024 * 1024,
                    frames: 64,
                },
                vec![],
            )
            .await;
        }
        id
    }
    async fn callback(&mut self, expected: &str) -> (u64, Value, Vec<u8>) {
        let f = self.recv().await;
        let Message::Callback {
            id, method, params, ..
        } = f.message
        else {
            panic!("预期回调 {expected}，收到 {:?}", f.message)
        };
        assert_eq!(method, expected);
        (id, params, f.payload)
    }
    async fn reply(&mut self, id: u64, result: Value, body: Vec<u8>) {
        self.send(Message::Result { id, result }, body).await
    }
    async fn request(&mut self, body: Value, protocol: &str) -> u64 {
        self.as_key("key", body, protocol).await
    }
    async fn as_key(&mut self, key: &str, body: Value, protocol: &str) -> u64 {
        let path = match protocol {
            "openai" => "/v1/responses",
            "anthropic" => "/v1/messages",
            _ => "/v1/chat/completions",
        };
        let transport = if body["type"] == "response.create" {
            "web_socket"
        } else if body["stream"] == true {
            "http_sse"
        } else {
            "http_json"
        };
        self.call(Stage::Request,json!({"settings_sources":{},"client_key_id":key,"account_group_ids":[],"request_id":"request","mount":"request","operation":"generate","protocol":protocol,"endpoint":path,"model":body["model"],"transport":transport}),body.to_string().into_bytes()).await
    }
    async fn next(&mut self) -> (u64, Value) {
        let (id, params, wire) = self.callback("host.middleware.next").await;
        assert_eq!(params["body"], "replace");
        (id, serde_json::from_slice(&wire).unwrap())
    }
    async fn finish(&mut self, id: u64) {
        self.reply(
            id,
            json!({"protocol":"openai","response":"downstream","status":200}),
            vec![],
        )
        .await;
        assert!(matches!(self.recv().await.message, Message::Result { .. }));
        assert!(matches!(
            self.recv().await.message,
            Message::End { error: None, .. }
        ));
    }
}

const PLAN: &str = "<collaboration_mode># Plan Mode (Conversational)\n</collaboration_mode>";
const DEFAULT: &str = "<collaboration_mode># Collaboration Mode: Default\n</collaboration_mode>";

impl Peer {
    async fn admin(&mut self, path: &str, body: Option<Value>) {
        let params = json!({"path":path,"method":if body.is_some(){"POST"}else{"GET"},"query":"","content_type":body.as_ref().map(|_|"application/json")});
        self.call(
            Stage::Management,
            params,
            body.map_or_else(Vec::new, |v| v.to_string().into_bytes()),
        )
        .await;
    }
    async fn result(&mut self, status: u16) -> Value {
        let reply = self.recv().await;
        let Message::Result { result, .. } = reply.message else {
            panic!("没有管理响应")
        };
        assert_eq!(result["status"], status);
        serde_json::from_slice(&reply.payload).unwrap()
    }
    async fn catalog_accounts(&mut self) {
        let (id, _, _) = self.callback("host.data.accounts.list").await;
        let accounts = json!({"schema_version":1,"next_cursor":null,"accounts":[{"account_id":"a","provider_id":"openai","name":"test","email":null,"group_ids":[],"enabled":true,"updated_at_ms":0}]});
        self.reply(id, json!({}), accounts.to_string().into_bytes())
            .await
    }
    async fn admin_data(&mut self, path: &str, data: Value) {
        let (id, request, _) = self.callback("host.http.dispatch").await;
        assert_eq!(request["uri"], path);
        assert_eq!(request["headers"], json!([]));
        self.reply(id,json!({"status":200,"version":"HTTP/1.1","headers":[],"body":{"kind":"handle","handle":"out"},"session":false}),vec![]).await;
        let (id, _, _) = self.callback("host.http.body_read").await;
        self.reply(
            id,
            json!({"eof":false}),
            json!({"code":200,"data":data}).to_string().into_bytes(),
        )
        .await;
        let (id, _, _) = self.callback("host.http.body_read").await;
        self.reply(id, json!({"eof":true}), vec![]).await;
    }
}

#[tokio::test]
async fn stream_keeps_frame_bytes_and_binds_websocket_continuation() {
    let mut p = configured().await;
    p.request(json!({"model":"F","stream":true,"input":[{"role":"developer","content":PLAN},{"role":"user","content":"plan it"}]}),"openai").await;
    let (id, body) = p.next().await;
    assert_eq!(body["model"], "planner");
    p.reply(id,json!({"response":"r","protocol":"openai","status":200,"body":{"handle":"out","framing":"sse_event"}}),vec![]).await;
    assert!(matches!(p.recv().await.message, Message::Result { .. }));
    let chunks = [
        "data: {\"type\":\"response.created\",\"response\":{\"id\":\"r\"}}\n\n",
        "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"r\",\"usage\":{\"total_tokens\":379}}}\n\n",
    ];
    let mut sent = 0;
    let mut received = 0;
    loop {
        let f = p.recv().await;
        match f.message {
            Message::Callback { id, method, .. } => {
                assert_eq!(method, "host.middleware.body_read");
                let eof = sent == chunks.len();
                let raw = chunks
                    .get(sent)
                    .copied()
                    .unwrap_or_default()
                    .as_bytes()
                    .to_vec();
                p.reply(id,json!({"framing":"sse_event","source_id":if eof{0}else{sent+1},"terminal":sent==1,"eof":eof}),raw).await;
                sent += 1;
            }
            Message::Stream { .. } => {
                let part = MiddlewareBodyFrame::decode(&f.payload).unwrap();
                assert_eq!(part.payload, chunks[received].as_bytes());
                received += 1;
            }
            Message::End { error: None, .. } => break,
            _ => panic!("流异常 {:?}", f.message),
        }
    }
    assert_eq!(received, 2);
    let ws = json!({"type":"response.create","model":"F","previous_response_id":"r","input":[{"type":"function_call_output","call_id":"tool","output":"Exited Plan Mode"}]});
    p.request(ws, "openai").await;
    let (id, body) = p.next().await;
    assert_eq!(body["model"], "planner");
    assert_eq!(body["type"], "response.create");
    assert!(body.get("reasoning").is_none());
    p.finish(id).await;
    p.as_key(
        "other",
        json!({"model":"F","input":"unrelated","previous_response_id":"r"}),
        "openai",
    )
    .await;
    let (id, body) = p.next().await;
    assert_eq!(body["model"], "worker");
    p.finish(id).await;
    p.request(json!({"type":"response.create","model":"F","previous_response_id":"r","input":[{"role":"developer","content":DEFAULT}]}),"openai").await;
    let (id, body) = p.next().await;
    assert_eq!(body["model"], "worker");
    assert_eq!(body["previous_response_id"], "r");
    p.finish(id).await;
}

fn draft(plan: &str, non_plan: &str, version: Option<u64>) -> Value {
    let fixed = |id: &str| json!({"allowed":[id],"outside":{"action":"fallback","model":id}});
    json!({"version":version,"models":{"plan":fixed(plan),"nonPlan":fixed(non_plan)}})
}
impl Peer {
    async fn save(&mut self, models: Value, version: u64) {
        self.admin("api/settings", Some(models.clone())).await;
        let (id, params, body) = self.callback("host.state.put").await;
        assert!(body.is_empty());
        assert_eq!(params["namespace"], "models");
        assert_eq!(params["key"], "targets");
        assert_eq!(params["expected_version"], models["version"]);
        assert_eq!(params["value"], models["models"]);
        self.state = Some(json!({"schema_version":2,"version":version,"value":params["value"]}));
        self.reply(id, json!({"version":version}), vec![]).await;
        let saved = self.result(200).await;
        assert_eq!(saved["version"], version);
        assert_eq!(saved["models"], models["models"]);
    }
    async fn preserved(&mut self) {
        let (id, params, wire) = self.callback("host.middleware.next").await;
        assert_eq!(params["body"], "preserve");
        assert!(wire.is_empty());
        self.finish(id).await;
    }
    async fn routed(&mut self, mut body: Value, protocol: &str, expected: &str) {
        self.request(body.clone(), protocol).await;
        // 一次 next 前没有 HTTP、模型推理或密钥回调。
        let (id, actual) = self.next().await;
        body["model"] = json!(expected);
        assert_eq!(actual, body);
        self.finish(id).await;
    }
}
async fn configured() -> Peer {
    let mut p = Peer::start().await;
    p.save(draft("planner", "worker", None), 1).await;
    p
}

#[tokio::test]
async fn clean_install_needs_no_secret_and_only_rewrites_after_save() {
    let mut p = Peer::start().await;
    p.admin("api/settings", None).await;
    assert_eq!(p.result(200).await, json!({"version":null,"models":null}));
    let req = json!({"model":"entry","instructions":PLAN,"input":"hi","reasoning":{"summary":"auto","effort":"xhigh"},"stream":true,"max_output_tokens":90123});
    p.request(req.clone(), "openai").await;
    p.preserved().await;
    p.save(draft("planner", "worker", None), 1).await;
    p.routed(req.clone(), "openai", "planner").await;
    p.save(draft("new", "worker", Some(1)), 2).await;
    p.routed(req.clone(), "openai", "new").await;
    let mut replacement = Peer::start().await;
    replacement.state = p.state;
    replacement.routed(req, "openai", "new").await;
}

#[tokio::test]
async fn codex_last_mode_wins_and_other_fields_survive() {
    let mut p = configured().await;
    for (marker, model) in [
        (PLAN, "planner"),
        (DEFAULT, "worker"),
        (
            "<collaboration_mode>\n# Collaboration Mode: Plan\n</collaboration_mode>",
            "planner",
        ),
    ] {
        p.routed(json!({"model":"entry","input":[{"role":"system","content":PLAN},{"role":"developer","content":[{"type":"input_text","text":marker}]},{"type":"configuration_update","reasoning":{"effort":"none"}},{"role":"user","content":"write code"},{"type":"function_call_output","output":"Exited Plan Mode"}],"tools":[{"type":"web_search"}],"reasoning":{"effort":"low"},"custom":1234567890123456789_u64}),"openai",model).await;
    }
    p.routed(
        json!({"model":"entry","input":"Please plan this task"}),
        "openai",
        "worker",
    )
    .await;
    p.routed(json!({"model":"entry","input":[{"role":"user","content":PLAN},{"role":"assistant","content":"Plan mode is active"}]}),"openai","worker").await;
}

#[tokio::test]
async fn messages_and_chat_preserve_thinking_and_ignore_tools() {
    let mut p = configured().await;
    for (marker, model) in [
        ("Plan mode is active", "planner"),
        ("## Exited Plan Mode", "worker"),
    ] {
        let reminder = format!("<system-reminder>\n{marker}\n</system-reminder>");
        p.routed(json!({"model":"entry","system":[{"type":"text","text":"Plan mode is active"}],"messages":[{"role":"user","content":[{"type":"text","text":reminder},{"type":"tool_result","content":"Plan mode is active"}]}],"thinking":{"type":"enabled","budget_tokens":2048},"max_tokens":4096}),"anthropic",model).await;
        p.routed(json!({"model":"entry","messages":[{"role":"user","content":reminder},{"role":"tool","content":"Exited Plan Mode"}],"reasoning_effort":"high","stream":true}),"chat_completions",model).await;
    }
}

#[tokio::test]
async fn unchanged_model_and_non_generation_preserve_original_bytes() {
    let mut p = configured().await;
    p.request(json!({"model":"worker","input":"normal"}), "openai")
        .await;
    p.preserved().await;
    p.request(
        json!({"model":"planner","instructions":PLAN,"input":"next"}),
        "openai",
    )
    .await;
    p.preserved().await;
    for (operation, path) in [
        ("query", "/v1/messages/count_tokens"),
        ("generate", "/v1/images/generations"),
    ] {
        p.call(Stage::Request,json!({"settings_sources":{},"client_key_id":"key","account_group_ids":[],"request_id":"request","mount":"request","operation":operation,"protocol":"openai","endpoint":path,"model":"entry","transport":"http_json"}),b"{}".to_vec()).await;
        p.preserved().await;
    }
}

#[tokio::test]
async fn invalid_models_do_not_overwrite_and_conflicts_reload() {
    let mut p = configured().await;
    let mut extra = draft("A", "B", Some(1));
    extra["extra"] = json!(true);
    let invalid = |policy: Value| {
        let mut v = draft("A", "B", Some(1));
        v["models"]["plan"] = policy;
        v
    };
    for bad in [
        extra,
        draft("", "B", Some(1)),
        draft("A", " B", Some(1)),
        invalid(json!({"allowed":["A","A"],"outside":{"action":"pass"}})),
        invalid(json!({"allowed":["A"],"outside":{"action":"fallback","model":"B"}})),
        invalid(json!({"allowed":["A"],"outside":{"action":"fallback"}})),
        invalid(json!({"allowed":[],"outside":{"action":"fallback","model":"A"}})),
        invalid(json!({"allowed":["A"],"outside":{"action":"pass","model":"A"}})),
        invalid(json!({"allowed":["A"],"outside":{"action":"unknown"}})),
        invalid(json!({"allowed":["A"]})),
    ] {
        p.admin("api/settings", Some(bad)).await;
        p.result(400).await;
    }
    p.admin("api/settings", Some(draft("A", "B", Some(1))))
        .await;
    let (id, _, _) = p.callback("host.state.put").await;
    p.send(
        Message::Error {
            id,
            error: gateway_plugin_sdk::PluginFault::new(
                gateway_plugin_sdk::ErrorCode::Conflict,
                "conflict",
            ),
        },
        vec![],
    )
    .await;
    p.result(409).await;
    p.routed(json!({"model":"A","input":"keep"}), "openai", "worker")
        .await;
}

#[tokio::test]
async fn directory_returns_only_model_ids() {
    let mut p = Peer::start().await;
    p.admin("api/accounts", None).await;
    p.catalog_accounts().await;
    assert_eq!(p.result(200).await["accounts"][0]["id"], "a");
    p.admin("api/catalog", Some(json!({"accountId":"other"})))
        .await;
    p.catalog_accounts().await;
    p.result(400).await;
    p.admin("api/catalog", Some(json!({"accountId":"a"}))).await;
    p.catalog_accounts().await;
    p.admin_data(
        "/api/admin/accounts/models?accountId=a",
        json!({"models":[{"id":"B","other":"private"},{"id":"A"},{"id":"B"},{"id":""}]}),
    )
    .await;
    assert_eq!(p.result(200).await, json!({"models":["A","B"]}));
}

#[tokio::test]
async fn downstream_error_is_not_replayed_and_cancel_releases_call() {
    let mut p = configured().await;
    p.request(json!({"model":"entry","input":"hi"}), "openai")
        .await;
    let (id, _) = p.next().await;
    let fault = gateway_plugin_sdk::PluginFault::new(
        gateway_plugin_sdk::ErrorCode::Upstream,
        "Test failure.",
    );
    p.send(
        Message::Error {
            id,
            error: fault.clone(),
        },
        vec![],
    )
    .await;
    let Message::Error { error, .. } = p.recv().await.message else {
        panic!("未透传错误")
    };
    assert_eq!(error, fault);
    let id = p
        .request(json!({"model":"entry","input":"cancel"}), "openai")
        .await;
    p.next().await;
    p.send(Message::Cancel { id }, vec![]).await;
    assert!(matches!(p.recv().await.message,Message::Cancelled{id:reply} if reply==id));
    p.routed(json!({"model":"entry","input":"again"}), "openai", "worker")
        .await;
}

#[tokio::test]
async fn scope_and_fallback_are_evaluated_separately_in_each_mode() {
    let mut p = Peer::start().await;
    let mut rules = json!({"version":null,"models":{
        "plan":{"allowed":["A","B","shared"],"outside":{"action":"fallback","model":"B"}},
        "nonPlan":{"allowed":["D","E","shared"],"outside":{"action":"pass"}}
    }});
    p.save(rules.clone(), 1).await;
    for (marker, id) in [
        (PLAN, "A"),
        (PLAN, "B"),
        (PLAN, "shared"),
        (DEFAULT, "D"),
        (DEFAULT, "shared"),
        (DEFAULT, "A"),
        (DEFAULT, "unknown"),
    ] {
        p.request(
            json!({"model":id,"instructions":marker,"input":"test","reasoning":{"effort":"low"}}),
            "openai",
        )
        .await;
        p.preserved().await;
    }
    for outside in ["D", "unknown", "a"] {
        p.routed(json!({"model":outside,"instructions":PLAN,"input":"test","reasoning":{"effort":"medium"}}),"openai","B").await;
    }
    rules["version"] = json!(1);
    rules["models"]["plan"]["outside"] = json!({"action":"pass"});
    rules["models"]["nonPlan"]["outside"] = json!({"action":"fallback","model":"E"});
    p.save(rules.clone(), 2).await;
    let mut replacement = Peer::start().await;
    replacement.state = p.state;
    replacement.admin("api/settings", None).await;
    rules["version"] = json!(2);
    assert_eq!(replacement.result(200).await, rules);
    replacement
        .request(
            json!({"model":"D","instructions":PLAN,"input":"test"}),
            "openai",
        )
        .await;
    replacement.preserved().await;
    replacement.routed(json!({"model":"A","messages":[{"role":"user","content":"test"}],"reasoning_effort":"low"}),"chat_completions","E").await;
    replacement.request(json!({"model":"D","messages":[{"role":"user","content":"test"}],"thinking":{"type":"disabled"}}),"anthropic").await;
    replacement.preserved().await;
}

#[tokio::test]
async fn policies_can_overlap_or_leave_one_mode_unrestricted() {
    let mut p = Peer::start().await;
    p.save(draft("same", "same", None), 1).await;
    let mut settings = draft("A", "B", Some(1));
    settings["models"]["nonPlan"] = json!({"allowed":[],"outside":{"action":"pass"}});
    p.save(settings, 2).await;
    p.request(json!({"model":"Z","input":"test"}), "openai")
        .await;
    p.preserved().await;
    p.routed(
        json!({"model":"Z","instructions":PLAN,"input":"test"}),
        "openai",
        "A",
    )
    .await;
}

#[tokio::test]
async fn migrate_fixed_settings_preserves_routing_and_rejects_broken_values() {
    let mut p = Peer::start().await;
    let mut batch = json!({"namespace":"models","from_schema_version":1,"to_schema_version":2,
        "records":[{"key":"targets","version":7,"value":{"plan":"A","nonPlan":"B"}}]});
    p.call(
        Stage::Configuration,
        json!({}),
        batch.to_string().into_bytes(),
    )
    .await;
    let frame = p.recv().await;
    assert!(matches!(frame.message,Message::Result{result,..} if result==json!({})));
    let changes: Value = serde_json::from_slice(&frame.payload).unwrap();
    let expected = draft("A", "B", Some(8));
    assert_eq!(
        changes,
        json!({"changes":[{"key":"targets","action":"replace","value":expected["models"]}]})
    );
    p.state = Some(json!({"schema_version":2,"version":8,"value":changes["changes"][0]["value"]}));
    p.admin("api/settings", None).await;
    assert_eq!(p.result(200).await, expected);
    p.routed(
        json!({"model":"B","instructions":PLAN,"input":"test"}),
        "openai",
        "A",
    )
    .await;
    p.routed(json!({"model":"A","input":"test"}), "openai", "B")
        .await;
    batch["records"][0]["value"]["plan"] = json!("");
    p.call(
        Stage::Configuration,
        json!({}),
        batch.to_string().into_bytes(),
    )
    .await;
    assert!(matches!(p.recv().await.message, Message::Error { .. }));
}
