//! 通过真实插件子进程和 SDK 帧模拟宿主回调，检查路由与流式返回

use gateway_plugin_sdk::{
    CallContext, Frame, Handshake, Manifest, Message, PROTOCOL_VERSION, Stage,
    call::middleware::{MiddlewareBodyDisposition, MiddlewareBodyFrame},
    client::{read_frame, write_frame},
};
use serde_json::{Value, json};
use std::{process::Stdio, sync::Arc, time::Duration};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

struct Peer {
    _child: Child,
    tx: ChildStdin,
    rx: ChildStdout,
    id: u64,
    state: Option<Value>,
    root: Arc<tempfile::TempDir>,
    instance: String,
}

impl Peer {
    async fn start() -> Self {
        Self::at(Arc::new(tempfile::tempdir().unwrap()), "test").await
    }
    async fn at(root: Arc<tempfile::TempDir>, instance: &str) -> Self {
        Self::with_configuration(root, instance, json!({})).await
    }
    async fn with_configuration(
        root: Arc<tempfile::TempDir>,
        instance: &str,
        configuration: Value,
    ) -> Self {
        let plugins = root.path().join("plugins");
        std::fs::create_dir_all(&plugins).unwrap();
        let work = tempfile::Builder::new()
            .prefix("plugin-")
            .tempdir_in(plugins)
            .unwrap()
            .keep();
        let mut child = Command::new(env!("CARGO_BIN_EXE_plan-router"))
            .current_dir(work)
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
            root,
            instance: instance.into(),
        };
        let manifest = Manifest::from_author_slice(include_bytes!("../plugin.json")).unwrap();
        let handshake = Handshake {
            protocol_version: PROTOCOL_VERSION,
            artifact_sha256: "a".repeat(64),
            plugin_id: manifest.plugin_id().unwrap(),
            instance_id: instance.into(),
            generation: 1,
            incarnation: "test".into(),
            configuration,
            contributes: manifest.contributes,
        };
        p.send(Message::Hello { handshake }, vec![]).await;
        assert!(matches!(p.recv().await.message, Message::Ready { .. }));
        p.call(Stage::Registration, json!({}), vec![]).await;
        let Message::Result { result, .. } = p.recv().await.message else {
            panic!("注册失败")
        };
        assert_eq!(result["contributes"]["middleware"]["version"], 7);
        assert_eq!(result["contributes"]["management"]["version"], 2);
        assert_eq!(result["contributes"]["observer"]["version"], 2);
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
            instance_id: self.instance.clone(),
            generation: 1,
            incarnation: "test".into(),
            stage,
            timeout_ms: if register {
                5000
            } else if stage == Stage::Observation {
                2000
            } else {
                30000
            },
            resource_stream: matches!(stage, Stage::Request | Stage::Attempt),
            resource_scope_id: format!("scope-{id}"),
            request_id: params["request_id"]
                .as_str()
                .or_else(|| params["data"]["request_id"].as_str())
                .map(str::to_owned),
            attempt_id: None,
            account_id: None,
            credential_revision: None,
            request: None,
        };
        let method = match stage {
            Stage::Registration => "plugin.register",
            Stage::Management => "management.handle",
            Stage::Configuration => "plugin.state.migrate",
            Stage::Observation => "observer.observe",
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
                    // CPR 3.65 的初始流量窗口
                    bytes: 256 * 1024,
                    frames: 32,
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
        self.with_id("request", key, body, protocol).await
    }
    async fn with_id(&mut self, request_id: &str, key: &str, body: Value, protocol: &str) -> u64 {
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
        self.call(Stage::Request,json!({"account_relation":"unknown","settings_sources":{},"client_key_id":key,"account_group_ids":[],"request_id":request_id,"mount":"request","operation":"generate","protocol":protocol,"endpoint":path,"model":body["model"],"transport":transport}),body.to_string().into_bytes()).await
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
    // 宿主持有源帧，透传必须归还未读的原句柄，观察路径则逐帧验证内容和终态
    async fn deliver_response(&mut self, call: u64, framing: &str, chunks: &[Vec<u8>]) -> bool {
        let handle = json!({"handle":format!("out-{call}"), "framing":framing});
        self.reply(
            call,
            json!({"response":"r","protocol":"openai","status":200,"body":handle}),
            vec![],
        )
        .await;
        let Message::Result { result, .. } = self.recv().await.message else {
            panic!("缺少响应头")
        };
        assert_eq!(result["response"], "r");
        let mut sent = 0;
        let mut received = 0;
        loop {
            let frame = self.recv().await;
            match frame.message {
                Message::Callback {
                    id, method, params, ..
                } => {
                    assert_eq!(method, "host.middleware.body_read");
                    assert_eq!(params["handle"], handle["handle"]);
                    let eof = sent == chunks.len();
                    let bytes = chunks.get(sent).cloned().unwrap_or_default();
                    assert!(bytes.len() as u64 <= params["maximum_bytes"].as_u64().unwrap());
                    self.reply(
                        id,
                        json!({
                            "framing":framing,"source_id":if eof {0} else {sent+1},
                            "terminal":sent+1==chunks.len(), "eof":eof
                        }),
                        bytes,
                    )
                    .await;
                    sent += 1;
                }
                Message::Stream { .. } => {
                    assert!(frame.payload.len() <= 256 * 1024);
                    let part = MiddlewareBodyFrame::decode(&frame.payload).unwrap();
                    assert_eq!(part.payload, chunks[received]);
                    // 映射帧由宿主按来源 ID 恢复终态，不能自行标记终态
                    assert!(!part.terminal);
                    assert_eq!(part.source_id(), received as u64 + 1);
                    assert_eq!(part.disposition(), MiddlewareBodyDisposition::Only);
                    received += 1;
                }
                Message::End { error: None, .. } => break,
                other => panic!("流异常 {other:?}"),
            }
        }
        if result["body"]["kind"] == "pass_through" {
            assert_eq!(result["body"]["body"], handle);
            assert_eq!((sent, received), (0, 0));
            true
        } else {
            assert_eq!(result["body"], json!({"kind":"stream","framing":framing}));
            assert_eq!((sent, received), (chunks.len() + 1, chunks.len()));
            false
        }
    }
}

fn response_created(size: usize, ws: bool) -> Vec<u8> {
    let encode = |padding: &str| {
        let event = json!({"type":"response.created","response":{"id":"r","tools":[{"description":padding}]}});
        if ws {
            event.to_string()
        } else {
            format!("event: response.created\ndata: {event}\n\n")
        }
    };
    encode(&"a".repeat(size - encode("").len())).into_bytes()
}

#[tokio::test]
async fn responses_pass_through_unread_host_bodies_even_above_the_credit_window() {
    let mut p = configured().await;
    for ws in [false, true] {
        let framing = if ws { "json_document" } else { "sse_event" };
        for kib in [128, 256, 850, 1024] {
            let id = format!("req-{framing}-{kib}");
            let mut req = json!({"model":"entry","stream":true,"instructions":PLAN,"input":"work"});
            if ws {
                req["type"] = json!("response.create");
            }
            p.with_id(&id, "dev", req, "openai").await;
            let (call, body) = p.next().await;
            assert_eq!(body["model"], "planner");
            let source = response_created(kib * 1024, ws);
            let done = r#"{"type":"response.completed","response":{"id":"r"}}"#;
            let terminal = if ws {
                done.to_owned()
            } else {
                format!("data: {done}\n\n")
            };
            assert!(
                p.deliver_response(call, framing, &[source, terminal.into_bytes()])
                    .await,
                "{id}"
            );
            p.completed(&id, "dev", true).await;
        }
    }
    let history = p.list(json!({"page":1,"pageSize":10})).await;
    assert_eq!(
        history["stats"]["last30Days"],
        json!({"inbound":8,"plan":8,"nonPlan":0,"converted":8})
    );
    assert!(
        history["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["outcome"]["input"] == 125)
    );
    p.routed(
        json!({"model":"entry","previous_response_id":"r","input":"continue"}),
        "openai",
        "worker",
    )
    .await;
}

#[tokio::test]
async fn opt_in_keeps_frame_bytes_and_binds_websocket_continuation() {
    let mut p = Peer::with_configuration(
        Arc::new(tempfile::tempdir().unwrap()),
        "test",
        json!({"observeResponseIds":true}),
    )
    .await;
    p.save(draft("planner", "worker", None), 1).await;
    p.request(json!({"model":"F","stream":true,"input":[{"role":"developer","content":PLAN},{"role":"user","content":"plan it"}]}),"openai").await;
    let (id, body) = p.next().await;
    assert_eq!(body["model"], "planner");
    let chunks = [
        response_created(128 * 1024, false),
        b"event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"r\",\"usage\":{\"total_tokens\":379}}}\n\n".to_vec(),
    ];
    assert!(!p.deliver_response(id, "sse_event", &chunks).await);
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
    json!({"version":version,"models":{"clientKeyIds":null,"plan":fixed(plan),"nonPlan":fixed(non_plan)}})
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
        // 一次 next 前没有 HTTP、模型推理或密钥回调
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
async fn codex_mode_survives_flattened_instructions_and_mid_turn_reminders() {
    let mut p = Peer::start().await;
    let mut rule = draft("entry", "worker", None);
    rule["models"]["clientKeyIds"] = json!(["dev"]);
    rule["models"]["plan"]["outside"] = json!({"action":"pass"});
    p.save(rule, 1).await;
    let permissions = format!(
        "<permissions instructions>{}</permissions instructions>",
        "例".repeat(128)
    );
    for (protocol, field, kind) in [
        ("openai", "input", "input_text"),
        ("chat_completions", "messages", "text"),
    ] {
        for (case, initial, change, plan) in [
            ("joined", PLAN, "", true),
            ("enter", DEFAULT, PLAN, true),
            ("leave", PLAN, DEFAULT, false),
        ] {
            let name = format!("{protocol}-{case}");
            let reminder = if change.is_empty() {
                String::new()
            } else {
                format!("<system-reminder>\n{permissions}{change}\n</system-reminder>")
            };
            let mut req = json!({"model":"entry","stream":true,field:[
                {"role":"system","content":format!("Codex\n\n{permissions}{initial}")},
                {"role":"user","content":"first"},
                {"role":"assistant","content":DEFAULT},
                {"role":"user","content":[{"type":kind,"text":format!("{reminder}continue")}]}
            ]});
            p.with_id(&name, "dev", req.clone(), protocol).await;
            if plan {
                p.preserved().await;
            } else {
                let (id, actual) = p.next().await;
                req["model"] = json!("worker");
                assert_eq!(actual, req, "{name}");
                p.finish(id).await;
            }
            let records = p.records().await;
            let row = records
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["id"] == name)
                .unwrap();
            assert_eq!(row["decision"]["plan"], plan);
            assert_eq!(row["decision"]["routed"], req["model"]);
            assert_eq!(
                row["decision"]["action"],
                if plan { "allowed" } else { "fallback" }
            );
        }
    }
}

#[tokio::test]
async fn chat_recognizes_translated_codex_notices_without_matching_user_quotes() {
    let mut p = configured().await;
    for (initial, notice, expected) in [
        (DEFAULT, PLAN.to_owned(), "planner"),
        (PLAN, DEFAULT.to_owned(), "worker"),
        (
            DEFAULT,
            format!("<permissions instructions>test</permissions instructions>\n\n{PLAN}"),
            "planner",
        ),
        (DEFAULT, format!("Please explain\n{PLAN}"), "worker"),
        (DEFAULT, format!("```xml\n{PLAN}\n```"), "worker"),
        (DEFAULT, format!("<system-reminder>\n{PLAN}"), "worker"),
        (
            DEFAULT,
            format!(
                "<system-reminder>\n{PLAN}\n</system-reminder><system-reminder>\n{DEFAULT}\n</system-reminder>run"
            ),
            "worker",
        ),
        (
            DEFAULT,
            format!("Please explain <system-reminder>\n{PLAN}\n</system-reminder>"),
            "worker",
        ),
        (
            DEFAULT,
            "<collaboration_mode># Plan Mode (Conversational)".into(),
            "worker",
        ),
        (DEFAULT, "Please plan this task".into(), "worker"),
        (DEFAULT, "<collaboration_mode># Plan for tomorrow\n</collaboration_mode>".into(),"worker"),
        (DEFAULT, "<system-reminder>\n<collaboration_mode>plan\n</collaboration_mode>\n</system-reminder>".into(),"worker"),
    ] {
        p.routed(
            json!({"model":"entry","messages":[
            {"role":"system","content":initial},
            {"role":"user","content":"first"},
            {"role":"assistant","content":PLAN},
            {"role":"user","content":notice},
            {"role":"user","content":"next"}
        ],"reasoning_effort":"medium"}),
            "chat_completions",
            expected,
        )
        .await;
    }
}

#[tokio::test]
async fn responses_recognizes_sub2api_developer_blocks_before_user_input() {
    let mut p = configured().await;
    let parts = |mode: &str| {
        json!({"role":"user","content":[
            {"type":"input_text","text":"<permissions instructions>demo</permissions instructions>"},
            {"type":"input_text","text":mode}
        ]})
    };
    for (initial, change, expected) in [
        (PLAN, None, "planner"),
        (DEFAULT, Some(PLAN), "planner"),
        (PLAN, Some(DEFAULT), "worker"),
    ] {
        let mut input = vec![parts(initial), json!({"role":"user","content":"start"})];
        if let Some(marker) = change {
            input.extend([
                json!({"role":"assistant","content":[{"type":"output_text","text":"ok"}]}),
                json!({"role":"user","content":[{"type":"input_text","text":marker}]}),
                json!({"role":"user","content":"continue"}),
            ]);
        }
        p.routed(
            json!({"model":"entry","input":input,"stream":true,"store":false}),
            "openai",
            expected,
        )
        .await;
    }
    for marker in [
        PLAN,
        "<collaboration_mode># Plan for tomorrow\n</collaboration_mode>",
    ] {
        p.routed(json!({"model":"entry","input":[{"role":"user","content":"start"},{"role":"assistant","content":"ok"},{"role":"user","content":marker}]}),"openai","worker").await;
    }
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
        p.call(Stage::Request,json!({"account_relation":"unknown","settings_sources":{},"client_key_id":"key","account_group_ids":[],"request_id":"request","mount":"request","operation":operation,"protocol":"openai","endpoint":path,"model":"entry","transport":"http_json"}),b"{}".to_vec()).await;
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
    let mut rules = json!({"version":null,"models":{"clientKeyIds":null,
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

#[tokio::test]
async fn only_selected_keys_apply_either_policy_and_scope_updates_immediately() {
    let mut p = Peer::start().await;
    let mut next = draft("A", "B", None);
    next["models"]["clientKeyIds"] = json!(["dev", "qa"]);
    p.save(next.clone(), 1).await;
    for (marker, target) in [(PLAN, "A"), (DEFAULT, "B")] {
        let req = json!({"model":"unlisted","instructions":marker,"input":"test","reasoning":{"effort":"low"}});
        for key in ["other", "DEV", "dev-2"] {
            p.as_key(key, req.clone(), "openai").await;
            p.preserved().await;
        }
        for key in ["dev", "qa"] {
            p.as_key(key, req.clone(), "openai").await;
            let (id, r) = p.next().await;
            assert_eq!(r["model"], target);
            assert_eq!(r["reasoning"]["effort"], "low");
            p.finish(id).await;
        }
    }
    next["version"] = json!(1);
    next["models"]["clientKeyIds"] = json!(["qa"]);
    p.save(next, 2).await;
    let req = json!({"model":"C","input":"next"});
    p.as_key("dev", req.clone(), "openai").await;
    p.preserved().await;
    let mut restarted = Peer::start().await;
    restarted.state = p.state;
    restarted.as_key("dev", req.clone(), "openai").await;
    restarted.preserved().await;
    restarted.as_key("qa", req, "openai").await;
    let (id, body) = restarted.next().await;
    assert_eq!(body["model"], "B");
    restarted.finish(id).await;
}

#[tokio::test]
async fn explicit_all_is_required_and_key_directory_is_paginated() {
    let mut p = Peer::start().await;
    for ids in [
        None,
        Some(json!([])),
        Some(json!(["dev", "dev"])),
        Some(json!([" "])),
    ] {
        let mut invalid = draft("A", "B", None);
        if let Some(ids) = ids {
            invalid["models"]["clientKeyIds"] = ids
        } else {
            invalid["models"]
                .as_object_mut()
                .unwrap()
                .remove("clientKeyIds");
        }
        p.admin("api/settings", Some(invalid)).await;
        p.result(400).await;
    }
    p.admin("api/keys", None).await;
    for (cursor, next, name, enabled) in [
        (Value::Null, json!("p2"), "dev", true),
        (json!("p2"), Value::Null, "old", false),
    ] {
        let (id, params, body) = p.callback("host.keys.list").await;
        assert!(body.is_empty());
        assert_eq!(params["cursor"], cursor);
        p.reply(
            id,
            json!({"keys":[{"id":name,"name":"team","enabled":enabled}],"next_cursor":next}),
            vec![],
        )
        .await;
    }
    assert_eq!(
        p.result(200).await,
        json!({"keys":[{"id":"dev","name":"team","enabled":true},{"id":"old","name":"team","enabled":false}]})
    );
    p.save(draft("A", "B", None), 1).await;
    p.as_key("future", json!({"model":"C","input":"test"}), "openai")
        .await;
    let (id, body) = p.next().await;
    assert_eq!(body["model"], "B");
    p.finish(id).await;
}

impl Peer {
    async fn completed(&mut self, id: &str, key: &str, success: bool) {
        let outcome = if success { "succeeded" } else { "failed" };
        self.call(Stage::Observation,json!({"event":"request_completed","data":{
            "event_id":format!("end-{id}"),"request_id":id,"config_revision":1,
            "operation":"generate","client_key_id":key,"upstream_model":"upstream",
            "completed_at_ms":12345,"terminal":{"outcome":outcome,"send_state":"sent","attempt_count":1,"client_status_code":if success{200}else{503}},
            "usage":{"input_tokens":125,"output_tokens":21,"timings":{"latency_ms":320}}
        }}),vec![]).await;
        assert!(matches!(self.recv().await.message, Message::Result { .. }));
    }
    async fn records(&mut self) -> Value {
        self.list(json!({"page":1,"pageSize":100})).await["items"].clone()
    }
    async fn list(&mut self, query: Value) -> Value {
        self.admin("api/records", Some(query)).await;
        self.result(200).await
    }
    fn db(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(
            self.root
                .path()
                .join("dusklin.plan-router")
                .join(format!("{}.sqlite3", self.instance)),
        )
        .unwrap()
    }
}

#[tokio::test]
async fn history_joins_by_request_and_key_redacts_content_and_survives_restart() {
    let mut p = Peer::start().await;
    let mut rule = draft("planner", "worker", None);
    rule["models"]["clientKeyIds"] = json!(["dev"]);
    rule["models"]["nonPlan"]["outside"] = json!({"action":"pass"});
    p.save(rule, 1).await;
    let task = json!({"model":"entry","input":"PRIVATE_TASK","instructions":PLAN,"reasoning":{"effort":"high"}});
    p.with_id("bypass", "other", task.clone(), "openai").await;
    p.preserved().await;
    p.completed("bypass", "other", true).await;
    assert!(p.records().await.as_array().unwrap().is_empty());
    p.with_id("plan-req", "dev", task, "openai").await;
    let (id, _) = p.next().await;
    p.finish(id).await;
    p.completed("plan-req", "other", true).await;
    assert!(p.records().await[0]["outcome"].is_null());
    p.with_id(
        "normal",
        "dev",
        json!({"model":"entry","input":"PRIVATE_TASK"}),
        "openai",
    )
    .await;
    p.preserved().await;
    p.completed("normal", "dev", false).await;
    p.completed("plan-req", "dev", true).await;
    p.completed("plan-req", "dev", false).await;
    // 一页只显示一行，统计覆盖全部命中项，范围外 Key 与上游另行改名不计为转换
    for (plan, total, plans, converted) in [
        (None, 2, 1, 1),
        (Some(true), 1, 1, 1),
        (Some(false), 1, 0, 0),
    ] {
        let result = p.list(json!({"page":1, "pageSize":1, "plan":plan})).await;
        assert_eq!(result["items"].as_array().unwrap().len(), 1);
        assert_eq!(result["total"], total);
        assert_eq!(
            result["stats"]["last30Days"],
            json!({
                "inbound": total, "plan": plans, "nonPlan": total - plans, "converted": converted
            })
        );
    }
    let empty = p
        .list(json!({"page":1,"pageSize":10,"search":"missing"}))
        .await;
    assert_eq!(empty["total"], 0);
    // 搜索只查明细，已被淘汰的请求 ID 不保存在统计中
    assert_eq!(empty["stats"]["last30Days"]["inbound"], 2);
    let rows = p.records().await;
    assert_eq!(rows.as_array().unwrap().len(), 2);
    assert!(!rows.to_string().contains("PRIVATE_TASK"));
    let raw: String = p
        .db()
        .query_row(
            "SELECT group_concat(decision || outcome) FROM requests",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(!raw.contains("PRIVATE_TASK"));
    let plan = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "plan-req")
        .unwrap();
    assert_eq!(
        plan["decision"],
        json!({"plan":true,"requested":"entry","routed":"planner","action":"fallback","effort":"high"})
    );
    assert_eq!(
        plan["outcome"],
        json!({"status":"succeeded","code":200,"upstream":"upstream","input":125,"output":21,"latencyMs":320})
    );
    let normal = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "normal")
        .unwrap();
    assert_eq!(normal["decision"]["plan"], false);
    assert_eq!(normal["decision"]["action"], "pass");
    assert_eq!(normal["outcome"]["status"], "failed");
    let root = p.root.clone();
    p._child.kill().await.unwrap();
    drop(p);
    let mut restarted = Peer::at(root.clone(), "test").await;
    assert_eq!(restarted.records().await, rows);
    let mut other = Peer::at(root, "second").await;
    assert_eq!(other.records().await, json!([]));
}

#[tokio::test]
async fn sqlite_keeps_more_than_200_rows_and_pages_filtered_results() {
    let mut p = configured().await;
    for i in 0..204 {
        let id = format!("id-{i:03}");
        let key = if i % 2 == 0 { "dev" } else { "team" };
        p.with_id(&id, key, json!({"model":"worker","input":"work"}), "openai")
            .await;
        p.preserved().await;
        p.completed(&id, key, true).await;
    }
    let results = p
        .list(json!({"page":3,"pageSize":100,"plan":false,"search":"WoRk"}))
        .await;
    assert_eq!(results["total"], 204);
    assert_eq!(results["stats"]["last30Days"]["plan"], 0);
    assert_eq!(results["stats"]["last30Days"]["converted"], 0);
    assert_eq!(results["missedUpdates"], 0);
    assert_eq!(results["items"].as_array().unwrap().len(), 4);
    assert_eq!(results["items"][3]["id"], "id-000");
    assert_eq!(results["items"][0]["decision"]["action"], "allowed");
    let filtered = p
        .list(json!({"page":99,"pageSize":10,"clientKeyId":"team","search":"id-00"}))
        .await;
    assert_eq!(filtered["total"], 5);
    assert_eq!(filtered["stats"]["last30Days"]["inbound"], 102);
    assert_eq!(filtered["page"], 1);
    assert_eq!(filtered["items"][0]["id"], "id-009");
    for filter in [
        json!({"plan":true}),
        json!({"clientKeyId":"unknown"}),
        json!({"search":"%_'"}),
    ] {
        let mut q = json!({"page":1,"pageSize":10});
        q.as_object_mut()
            .unwrap()
            .extend(filter.as_object().unwrap().clone());
        assert_eq!(p.list(q).await["total"], 0);
    }
    for q in [
        json!({"page":0,"pageSize":1}),
        json!({"page":1,"pageSize":101}),
        json!({"page":1,"pageSize":1,"other":true}),
    ] {
        p.admin("api/records", Some(q)).await;
        p.result(400).await;
    }
}

#[tokio::test]
async fn sqlite_caps_details_without_losing_counts_or_reviving_evicted_requests() {
    let mut p = configured().await;
    assert_eq!(p.records().await, json!([]));
    let db = p.db();
    // 同一毫秒的记录按请求 ID 排序，跨 Key 共享明细上限
    db.execute_batch(
        "WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i < 10000)
         INSERT INTO requests(id,client_key_id,started_at,endpoint,plan,decision)
         SELECT printf('old-%05d', i), 'team', unixepoch()*1000-60000, '/v1/responses', 1,
         json_object('requested','entry','routed','planner','action','fallback','plan',json('true'))
         FROM seq;",
    )
    .unwrap();
    for _ in 0..2 {
        p.with_id(
            "newest",
            "dev",
            json!({"model":"worker","input":"work"}),
            "openai",
        )
        .await;
        p.preserved().await;
    }
    p.completed("old-00001", "team", true).await;
    let q = json!({"page":1,"pageSize":1});
    let result = p.list(q.clone()).await;
    assert_eq!(result["total"], 9999);
    assert_eq!(result["items"][0]["id"], "newest");
    assert_eq!(
        result["stats"]["last30Days"],
        json!({
            "inbound":10001,"plan":10000,"nonPlan":1,"converted":10000
        })
    );
    let team = p
        .list(json!({"page":9999,"pageSize":1,"clientKeyId":"team"}))
        .await;
    assert_eq!(team["total"], 9998);
    assert_eq!(team["items"][0]["id"], "old-00003");
    assert_eq!(team["stats"]["last30Days"]["inbound"], 10000);
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM requests", [], |r| r.get::<_, u32>(0))
            .unwrap(),
        9999
    );
    let root = p.root.clone();
    p._child.kill().await.unwrap();
    let mut restarted = Peer::at(root, "test").await;
    assert_eq!(restarted.list(q).await, result);
}

#[tokio::test]
async fn sqlite_counts_beijing_calendar_days_and_prunes_expired_rows_on_reopen() {
    let mut p = configured().await;
    assert_eq!(p.records().await, json!([]));
    let db = p.db();
    // 北京时间零点、前一毫秒和各窗口的左右边界
    let midnight: i64 = db
        .query_row(
            "SELECT unixepoch('now','+8 hours','start of day','-8 hours')*1000",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let day = 86_400_000;
    for (id, age) in [
        0,
        1,
        day,
        day + 1,
        6 * day,
        6 * day + 1,
        29 * day,
        29 * day + 1,
    ]
    .into_iter()
    .enumerate()
    {
        db.execute(
            "INSERT INTO requests(id,client_key_id,started_at,endpoint,plan,decision)
            VALUES(?1, 'dev', ?2, '/v1/responses', 0, ?3)",
            rusqlite::params![
                id.to_string(),
                midnight - age,
                json!({"requested":"A","routed":"A","plan":false,"action":"allowed"}).to_string()
            ],
        )
        .unwrap();
    }
    let result = p.list(json!({"page":1,"pageSize":10})).await;
    assert_eq!(result["total"], 7);
    assert_eq!(result["items"][6]["id"], "6");
    for (window, n) in [
        ("today", 1),
        ("yesterday", 2),
        ("last7Days", 5),
        ("last30Days", 7),
    ] {
        assert_eq!(
            result["stats"][window],
            json!({"inbound":n,"plan":0,"nonPlan":n,"converted":0}),
            "{window}"
        );
    }
    let mut restarted = Peer::at(p.root.clone(), "test").await;
    assert_eq!(restarted.records().await, result["items"]);
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM requests", [], |r| r.get::<_, u32>(0))
            .unwrap(),
        7
    );
    assert_eq!(
        db.query_row("SELECT SUM(inbound) FROM daily_stats", [], |r| r
            .get::<_, u32>(0))
            .unwrap(),
        7
    );
}

#[tokio::test]
async fn sqlite_unavailable_reports_failure_without_affecting_routing() {
    let root = Arc::new(tempfile::tempdir().unwrap());
    std::fs::write(root.path().join("dusklin.plan-router"), "occupied").unwrap();
    let mut p = Peer::at(root, "test").await;
    p.save(draft("planner", "worker", None), 1).await;
    p.routed(json!({"model":"other","input":"work"}), "openai", "worker")
        .await;
    p.admin("api/records", Some(json!({"page":1,"pageSize":20})))
        .await;
    let error = p.result(503).await;
    assert!(!error.to_string().contains(p.root.path().to_str().unwrap()));
}

#[tokio::test]
async fn sqlite_flushes_pending_records_on_normal_shutdown() {
    let mut p = configured().await;
    assert_eq!(p.records().await, json!([]));
    let db = p.db();
    // 暂时占用写锁，测试记录排队时的业务响应与正常退出
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    p.with_id(
        "last",
        "dev",
        json!({"model":"worker","input":"work"}),
        "openai",
    )
    .await;
    p.preserved().await;
    p.completed("last", "dev", true).await;
    p.send(Message::Shutdown, vec![]).await;
    tokio::time::sleep(Duration::from_millis(80)).await;
    db.execute_batch("COMMIT").unwrap();
    let status = tokio::time::timeout(Duration::from_secs(6), p._child.wait())
        .await
        .unwrap()
        .unwrap();
    assert!(status.success());
    let mut restarted = Peer::at(p.root.clone(), "test").await;
    let rows = restarted.records().await;
    assert_eq!(rows[0]["id"], "last");
    assert_eq!(rows[0]["outcome"]["status"], "succeeded");
}

impl Peer {
    async fn raw_responses(&mut self, wire: Vec<u8>) {
        self.call(Stage::Request, json!({
            "account_relation":"unknown","settings_sources":{}, "client_key_id":"key", "account_group_ids":[],
            "request_id":"raw","mount":"request","operation":"generate",
            "protocol":"openai","endpoint":"/v1/responses","model":"entry","transport":"http_sse"
        }), wire).await;
    }
}

#[tokio::test]
async fn large_fallback_replaces_only_the_top_level_model_token() {
    let mut p = Peer::start().await;
    let target = "计划/\"longer\\id";
    p.save(draft(target, "worker", None), 1).await;
    let before = br#" { "ext" : { "model": "entry", "n": 1.0000e+09 }, "mo\u0064el" : "#;
    let after = br#" , "input" : [{"type":"function_call_output","output":""#;
    let end = br#""}, {"role":"developer","content":[{"type":"input_text","text":"\u003ccollaboration_mode># Plan Mode\n\u003c/collaboration_mode>"}]}, {"role":"assistant","content":"Exited Plan Mode"}, {"type":"configuration_update","reasoning":{"effort":"xhigh"}}], "instructions":"Exited Plan Mode", "stream":true }   "#;
    let size = 34 * 1024 * 1024;
    let mut wire = [before.as_slice(), br#""en\u0074ry""#, after].concat();
    wire.resize(wire.len() + size, b'x');
    wire.extend_from_slice(end);
    p.raw_responses(wire).await;
    let (id, params, payload) = p.callback("host.middleware.next").await;
    assert_eq!(params["body"], "replace");
    let model = serde_json::to_vec(target).unwrap();
    let prefix = [before.as_slice(), &model, after].concat();
    assert!(payload.starts_with(&prefix));
    assert_eq!(payload.len(), prefix.len() + size + end.len());
    assert!(
        payload[prefix.len()..prefix.len() + size]
            .iter()
            .all(|&b| b == b'x')
    );
    assert!(payload.ends_with(end));
    p.finish(id).await;
    let row = &p.records().await[0];
    assert_eq!(row["decision"]["plan"], true);
    assert_eq!(row["decision"]["effort"], "xhigh");
    assert_eq!(row["decision"]["routed"], target);
}

#[tokio::test]
async fn fallback_preserves_extensions_and_uses_the_last_valid_effort() {
    let mut p = Peer::start().await;
    p.save(draft("P", "N", None), 1).await;
    let before = br##"{"input":[{"role":"user","content":"# pLaN mOdE is active"},null,{"role":"tool","content":"Exited Plan Mode"},{"type":"configuration_\u0075pdate","reasoning":{"effort":"max"}},{"type":"configuration_update","reasoning":{"effort":null}}],"reasoning":{"effort":"low"},"other":{"model":"entry","x":12345678901234567890123456789},"model" : "##;
    p.raw_responses([before.as_slice(), br#""entry" }"#].concat())
        .await;
    let (id, params, payload) = p.callback("host.middleware.next").await;
    assert_eq!(params["body"], "replace");
    assert_eq!(payload, [before.as_slice(), br#""P" }"#].concat());
    p.finish(id).await;
    assert_eq!(p.records().await[0]["decision"]["effort"], "max");
}

#[tokio::test]
async fn incomplete_or_ambiguous_model_is_not_patched() {
    let mut p = configured().await;
    for wire in [
        r#"{"model":"entry","input":["x"]"#,
        r#"{"model":"entry"} {}"#,
        r#"{"model":"entry","mo\u0064el":"worker"}"#,
        r#"{"other":{"model":"entry"}}"#,
        r#"{"model":null}"#,
    ] {
        p.raw_responses(wire.as_bytes().to_vec()).await;
        p.preserved().await;
    }
    assert!(p.records().await.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn marker_filter_keeps_escaped_fields_and_does_not_join_unrelated_turns() {
    let mut p = configured().await;
    for marker in [
        "PLAn mode is active",
        "plan MOde IS ACTIVE",
        "PLAN Mode is active",
        "PlAn mOdE iS aCtIvE",
    ] {
        p.routed(
            json!({"model":"entry","messages":[{"role":"user","content":marker}]}),
            "anthropic",
            "planner",
        )
        .await;
    }
    let wire = br#"{"model":"entry","input":[{"role":"user","content":"<collaboration_mode># Plan Mode\n</collaboration_mode>"},{"role":"assistant","content":"ok"},{"role":"user","content":"hello"}]}"#;
    p.raw_responses(wire.to_vec()).await;
    let (id, result) = p.next().await;
    assert_eq!(result["model"], "worker");
    p.finish(id).await;
    let wire = br#"{"model":"entry","input":[{"role":"developer","content":"<Collaboration_Mode># Default Mode"},{"role":"user","content":[{"type":"input_text","text":"\u0050lan\u0020mode is active"}]}]}"#;
    p.raw_responses(wire.to_vec()).await;
    let (id, result) = p.next().await;
    assert_eq!(result["model"], "planner");
    p.finish(id).await;
}
