//! 按消息顺序读取客户端模式标记，工具结果和助手回复不参与判断

use serde_json::Value;

fn heading(s: &str) -> Option<bool> {
    let title = s.trim().trim_start_matches('#').trim_start();
    let title = title
        .strip_prefix("collaboration mode:")
        .unwrap_or(title)
        .trim_start();
    match title.split([' ', '<', '\t']).next()? {
        "plan" => Some(true),
        "default" => Some(false),
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum Source {
    Instruction,
    User,
    BeforeUser,
    ClaudeUser,
}

const OPEN: &str = "<collaboration_mode>";
const CLOSE: &str = "</collaboration_mode>";

// Magpie 会无分隔符拼接开发者指令，模式块可能紧跟在前一个 XML 块之后
fn codex_mode(text: &str, forwarded: bool) -> Option<bool> {
    let mut mode = None;
    for (start, _) in text.match_indices('<') {
        let tail = &text[start..];
        if !tail
            .get(..OPEN.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(OPEN))
        {
            continue;
        }
        let before = text[..start].trim_end_matches([' ', '\t', '\r']);
        if !before.is_empty() && !before.ends_with(['\n', '>']) {
            continue;
        }
        let title = tail[OPEN.len()..].trim_start();
        let prefix = &title[..title.floor_char_boundary(192.min(title.len()))];
        let Some(line) = prefix.lines().next() else {
            continue;
        };
        let line = line.split('<').next().unwrap_or_default().trim();
        if forwarded {
            // 用户角色中的内容只认客户端的完整标题，普通描述和引用不触发路由
            mode = match line {
                "# Plan Mode (Conversational)" | "# Plan Mode" | "# Collaboration Mode: Plan" => {
                    Some(true)
                }
                "# Collaboration Mode: Default" | "# Default Mode" => Some(false),
                _ => mode,
            };
        } else {
            mode = heading(&line.to_ascii_lowercase()).or(mode);
        }
    }
    mode
}

// 转换器会将中途切换的开发者指令放到用户角色下，只接受完整的模式块
fn forwarded_mode(text: &str, before_user: bool) -> Option<bool> {
    let mut rest = text.trim_start();
    let mut mode = None;
    // Magpie 可将多个提醒和实际用户输入合并，提醒之外的文本不参与 Codex 判断
    while let Some(body) = rest.strip_prefix("<system-reminder>") {
        let Some((notice, remaining)) = body.split_once("</system-reminder>") else {
            break;
        };
        if let Some((closed, _)) = notice.rsplit_once(CLOSE) {
            mode = codex_mode(closed, true).or(mode);
        }
        rest = remaining.trim_start();
    }
    // Sub2API 的两个协议转换方向都可能把 developer 降为 user
    // 只在紧邻下一条用户消息时接受独立指令块，避免将用户当前提问当成模式
    if before_user {
        let notice = text.trim();
        let notice = notice
            .strip_prefix("<permissions instructions>")
            .and_then(|s| s.split_once("</permissions instructions>"))
            .map_or(notice, |(_, tail)| tail.trim_start());
        if notice.starts_with(OPEN)
            && let Some(closed) = notice.strip_suffix(CLOSE)
        {
            mode = codex_mode(closed, true).or(mode);
        }
    }
    mode
}

fn inspect(text: &str, source: Source, mode: &mut Option<bool>) {
    let codex = match source {
        Source::Instruction => codex_mode(text, false),
        Source::BeforeUser => forwarded_mode(text, true),
        Source::User => forwarded_mode(text, false),
        Source::ClaudeUser => None,
    };
    if let Some(active) = codex {
        *mode = Some(active);
        return;
    }
    for raw in text.lines() {
        let line = raw.trim();
        let prefix = line[..line.floor_char_boundary(192.min(line.len()))].to_ascii_lowercase();
        let marker = prefix
            .strip_prefix("<system-reminder>")
            .unwrap_or(&prefix)
            .trim_start()
            .trim_start_matches('#')
            .trim_start();
        if marker.starts_with("plan mode is active") || marker.starts_with("exited plan mode") {
            *mode = Some(marker.rfind("plan mode is active") > marker.rfind("exited plan mode"));
        }
    }
}

fn content(value: &Value, source: Source, mode: &mut Option<bool>) {
    if let Some(s) = value.as_str() {
        inspect(s, source, mode);
    } else if let Some(parts) = value.as_array() {
        for part in parts {
            if matches!(part["type"].as_str(), Some("input_text" | "text"))
                && let Some(s) = part["text"].as_str()
            {
                inspect(s, source, mode);
            }
        }
    }
}

pub fn detect(body: &Value, protocol: &str) -> Option<bool> {
    let mut mode = None;
    for name in ["system", "instructions"] {
        content(&body[name], Source::Instruction, &mut mode);
    }
    let items = &body[if protocol == "openai" {
        "input"
    } else {
        "messages"
    }];
    let Some(messages) = items.as_array() else {
        return mode;
    };
    for (index, msg) in messages.iter().enumerate() {
        if !matches!(msg["type"].as_str(), None | Some("message")) {
            continue;
        }
        match msg["role"].as_str() {
            Some("developer" | "system") => {
                content(&msg["content"], Source::Instruction, &mut mode)
            }
            Some("user") => {
                let source = if protocol == "anthropic" {
                    Source::ClaudeUser
                } else if messages
                    .get(index + 1)
                    .is_some_and(|next| next["role"] == "user")
                {
                    Source::BeforeUser
                } else {
                    Source::User
                };
                content(&msg["content"], source, &mut mode);
            }
            _ => {}
        }
    }
    mode
}

// 只提取已知档位用于记录，避免把用户提交的任意字段写入历史
pub fn effort(body: &Value, protocol: &str) -> Option<String> {
    let value = match protocol {
        "openai" => body["input"]
            .as_array()
            .and_then(|input| {
                input.iter().rev().find(|item| {
                    item["type"] == "configuration_update"
                        && item["reasoning"]["effort"].is_string()
                })
            })
            .map_or(
                &body["reasoning"]["effort"],
                |item| &item["reasoning"]["effort"],
            ),
        "chat_completions" => &body["reasoning_effort"],
        "anthropic" => &body["output_config"]["effort"],
        _ => return None,
    };
    value
        .as_str()
        .filter(|s| {
            matches!(
                *s,
                "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra"
            )
        })
        .map(str::to_owned)
}
