//! 按消息顺序读取客户端模式标记，工具结果和助手回复不参与判断。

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

fn inspect(text: &str, instruction: bool, mode: &mut Option<bool>) {
    let mut next_heading = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        // 只对指令的开头做大小写归一，普通长文本无需复制。
        let prefix = line[..line.floor_char_boundary(192.min(line.len()))].to_ascii_lowercase();
        if instruction {
            if next_heading {
                *mode = heading(&prefix).or(*mode);
                next_heading = false;
            }
            if let Some(tag) = prefix.strip_prefix("<collaboration_mode>") {
                next_heading = tag.trim().is_empty();
                if !next_heading {
                    *mode = heading(tag).or(*mode);
                }
                continue;
            }
        }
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

fn content(value: &Value, instruction: bool, mode: &mut Option<bool>) {
    if let Some(s) = value.as_str() {
        inspect(s, instruction, mode);
    } else if let Some(parts) = value.as_array() {
        for part in parts {
            if matches!(part["type"].as_str(), Some("input_text" | "text"))
                && let Some(s) = part["text"].as_str()
            {
                inspect(s, instruction, mode);
            }
        }
    }
}

pub fn detect(body: &Value, protocol: &str) -> Option<bool> {
    let mut mode = None;
    for name in ["system", "instructions"] {
        content(&body[name], true, &mut mode);
    }
    let items = &body[if protocol == "openai" {
        "input"
    } else {
        "messages"
    }];
    for msg in items.as_array().into_iter().flatten() {
        match msg["role"].as_str() {
            Some("developer" | "system") => content(&msg["content"], true, &mut mode),
            Some("user") => content(&msg["content"], false, &mut mode),
            _ => {}
        }
    }
    mode
}
