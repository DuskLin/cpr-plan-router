//! 从原文借用路由字段，按顺序检查消息，每次只解码需要判断的文本

use super::{Source, inspect};
use memchr::memmem;
use serde::{
    Deserialize, Deserializer,
    de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor},
};
use serde_json::value::RawValue;
use std::{borrow::Cow, fmt, ops::Range};

#[derive(Default)]
pub struct Request<'a> {
    model: Option<&'a RawValue>,
    system: Option<&'a RawValue>,
    instructions: Option<&'a RawValue>,
    previous_response_id: Option<&'a RawValue>,
    reasoning: Option<&'a RawValue>,
    reasoning_effort: Option<&'a RawValue>,
    output_config: Option<&'a RawValue>,
    messages: Signals<'a>,
}

#[derive(Default)]
struct Signals<'a> {
    mode: Option<bool>,
    effort: Option<Cow<'a, str>>,
}

#[derive(Default, Deserialize)]
struct Item<'a> {
    #[serde(borrow, rename = "type")]
    kind: Option<&'a RawValue>,
    #[serde(borrow)]
    role: Option<&'a RawValue>,
    #[serde(borrow)]
    content: Option<&'a RawValue>,
    #[serde(borrow)]
    text: Option<&'a RawValue>,
    #[serde(borrow)]
    reasoning: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct Text<'a>(#[serde(borrow)] Cow<'a, str>);

fn text(raw: Option<&RawValue>) -> Option<Cow<'_, str>> {
    let s = raw?.get();
    if !s.starts_with('"') {
        return None;
    }
    serde_json::from_str::<Text>(s).ok().map(|t| t.0)
}

fn effort(raw: Option<&RawValue>) -> Option<Cow<'_, str>> {
    #[derive(Deserialize)]
    struct Reasoning<'a> {
        #[serde(borrow)]
        effort: Option<&'a RawValue>,
    }
    let r = object::<Reasoning>(raw?)?;
    text(r.effort)
}

fn object<'a, T: Deserialize<'a>>(raw: &'a RawValue) -> Option<T> {
    let s = raw.get();
    if !s.starts_with('{') {
        return None;
    }
    serde_json::from_str(s).ok()
}

// 这里只能排除不含任何标记的原文，实际模式始终由角色、位置和完整标记决定
// Unicode 转义可能隐藏标记或字段名，必须回到 JSON 解码路径
fn possible_marker(s: &str) -> bool {
    // XML 起始标签与空格后的 mo 均可能混用大小写
    const PLAN: &[u8] = b"plan";
    const MARKER: &[u8] = b"plan mode";
    let bytes = s.as_bytes();
    memmem::find(bytes, br"\u").is_some()
        || [b"<c".as_slice(), b"<C", b" mo", b" mO", b" Mo", b" MO"]
            .iter()
            .any(|prefix| {
                memmem::find_iter(bytes, prefix).any(|i| {
                    if bytes[i] == b'<' {
                        bytes
                            .get(i..i + super::OPEN.len())
                            .is_some_and(|v| v.eq_ignore_ascii_case(super::OPEN.as_bytes()))
                    } else {
                        i.checked_sub(PLAN.len())
                            .and_then(|start| bytes.get(start..start + MARKER.len()))
                            .is_some_and(|v| v.eq_ignore_ascii_case(MARKER))
                    }
                })
            })
}

fn relevant(raw: &RawValue, responses: bool) -> bool {
    possible_marker(raw.get())
        || responses && memmem::find(raw.get().as_bytes(), b"configuration_update").is_some()
}

fn content(raw: Option<&RawValue>, source: Source, mode: &mut Option<bool>) {
    let Some(raw) = raw else {
        return;
    };
    if raw.get().starts_with(['"', '[']) && possible_marker(raw.get()) {
        // 只读取已经验证边界的文本和数组，无法解码的消息不提供模式
        let mut read = serde_json::Deserializer::from_str(raw.get());
        let _ = read.deserialize_any(Content(source, mode));
    }
}

struct Content<'a>(Source, &'a mut Option<bool>);

impl<'de> Visitor<'de> for Content<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("message text or content parts")
    }

    // 直接使用解码器给出的临时文本，转义长字符串不再额外复制
    fn visit_str<E>(self, s: &str) -> Result<(), E> {
        inspect(s, self.0, self.1);
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        while let Some(raw) = seq.next_element::<&RawValue>()? {
            if let Some(part) = object::<Item>(raw)
                && matches!(text(part.kind).as_deref(), Some("input_text" | "text"))
                && let Some(value) = part.text
                && value.get().starts_with('"')
            {
                content(Some(value), self.0, self.1);
            }
        }
        Ok(())
    }
}

// 在顶层对象反序列化时逐条消费消息，不保留消息数组
struct Messages<'a>(&'a str);

impl<'de> DeserializeSeed<'de> for Messages<'_> {
    type Value = Signals<'de>;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Messages<'_> {
    type Value = Signals<'de>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("request input or messages")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut signals = Signals::default();
        let responses = self.0 == "openai";
        let mut pending = None;
        while let Some(raw) = seq.next_element::<&'de RawValue>()? {
            if pending.is_none() && !relevant(raw, responses) {
                continue;
            }
            let item: Item = object(raw).unwrap_or_default();
            let role = text(item.role);
            // Sub2API 降级的开发者指令要等到读到下一条角色才能判断
            let source = if role.as_deref() == Some("user") {
                Source::BeforeUser
            } else {
                Source::User
            };
            content(pending.take(), source, &mut signals.mode);
            match text(item.kind).as_deref() {
                Some("configuration_update") if responses => {
                    if let Some(next) = effort(item.reasoning) {
                        signals.effort = Some(next);
                    }
                    continue;
                }
                Some(kind) if kind != "message" => continue,
                _ => {}
            }
            match role.as_deref() {
                Some("developer" | "system") => {
                    content(item.content, Source::Instruction, &mut signals.mode)
                }
                Some("user") if self.0 == "anthropic" => {
                    content(item.content, Source::ClaudeUser, &mut signals.mode)
                }
                Some("user") => pending = item.content,
                _ => {}
            }
        }
        content(pending, Source::User, &mut signals.mode);
        Ok(signals)
    }

    // 字符串 input 是普通提问，不解析其中的模式标记
    fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
        Ok(Signals::default())
    }
    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(Signals::default())
    }
    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok(Signals::default())
    }
    fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
        Ok(Signals::default())
    }
    fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
        Ok(Signals::default())
    }
    fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
        Ok(Signals::default())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(Signals::default())
    }
}

struct ReadRequest<'a>(&'a str);

impl<'de> Visitor<'de> for ReadRequest<'_> {
    type Value = Request<'de>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a model request")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut body = Request::default();
        let messages = if self.0 == "openai" {
            "input"
        } else {
            "messages"
        };
        while let Some(Text(key)) = map.next_key()? {
            match key.as_ref() {
                "model" => {
                    if body.model.is_some() {
                        return Err(serde::de::Error::duplicate_field("model"));
                    }
                    body.model = Some(map.next_value()?);
                }
                "system" => body.system = map.next_value()?,
                "instructions" => body.instructions = map.next_value()?,
                "previous_response_id" => body.previous_response_id = map.next_value()?,
                "reasoning" => body.reasoning = map.next_value()?,
                "reasoning_effort" => body.reasoning_effort = map.next_value()?,
                "output_config" => body.output_config = map.next_value()?,
                key if key == messages => body.messages = map.next_value_seed(Messages(self.0))?,
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(body)
    }
}

impl<'a> Request<'a> {
    pub fn parse(wire: &'a [u8], protocol: &str) -> Option<Self> {
        let mut reader = serde_json::Deserializer::from_str(std::str::from_utf8(wire).ok()?);
        let result = reader.deserialize_map(ReadRequest(protocol)).ok()?;
        reader.end().ok()?;
        Some(result)
    }

    pub fn model(&self) -> Option<Cow<'a, str>> {
        text(self.model)
    }

    // 定位顶层 model 的原始 JSON 值，嵌套同名字段、空白和数字格式全部保留
    pub fn model_range(&self, wire: &[u8]) -> Option<Range<usize>> {
        let value = self.model?.get().as_bytes();
        let start = value.as_ptr().addr().checked_sub(wire.as_ptr().addr())?;
        let range = start..start.checked_add(value.len())?;
        (wire.get(range.clone()) == Some(value)).then_some(range)
    }

    pub fn previous_id(&self) -> Option<Cow<'a, str>> {
        text(self.previous_response_id).filter(|id| id.len() <= 512)
    }

    pub fn inspect(&self, protocol: &str) -> (Option<bool>, Option<String>) {
        let mut mode = self.messages.mode;
        if mode.is_none() {
            content(self.instructions, Source::Instruction, &mut mode);
            if mode.is_none() {
                content(self.system, Source::Instruction, &mut mode);
            }
        }
        let level = match protocol {
            "openai" => self
                .messages
                .effort
                .as_deref()
                .map(Cow::Borrowed)
                .or_else(|| effort(self.reasoning)),
            "chat_completions" => text(self.reasoning_effort),
            "anthropic" => effort(self.output_config),
            _ => None,
        };
        let level = level
            .filter(|s| {
                matches!(
                    s.as_ref(),
                    "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra"
                )
            })
            .map(Cow::into_owned);
        (mode, level)
    }
}
