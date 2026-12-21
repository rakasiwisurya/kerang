//! Wire types for the conversation, shaped for the OpenAI-compatible API that
//! llama-server exposes.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

/// A tool invocation produced by the model. `arguments` stays a raw JSON
/// string: that is exactly how llama-server delivers it, and it lets the
/// guardrails compare calls before the JSON is ever parsed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

/// What a tool returned. `ok` mirrors "exit 0 / HTTP 2xx" — never the model's
/// own claim (guardrail #4: verification is external).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolResult {
    pub call_id: String,
    pub name: String,
    pub ok: bool,
    pub output: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "role", rename_all = "lowercase")]
pub enum Message {
    System {
        content: String,
    },
    User {
        content: String,
    },
    Assistant {
        #[serde(default)]
        content: Option<String>,
        #[serde(default)]
        tool_calls: Vec<ToolCall>,
    },
    Tool {
        call_id: String,
        name: String,
        content: String,
    },
}

/// The wire shape llama-server accepts is OpenAI's, not ours: assistant tool
/// calls must carry `"type":"function"` and `function.{name,arguments}`, and
/// tool results use `tool_call_id` (llama.cpp rejects anything else with
/// "Failed to parse messages: Missing tool call type"). So serialise by hand.
impl Serialize for Message {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        match self {
            Message::System { content } => {
                map.serialize_entry("role", "system")?;
                map.serialize_entry("content", content)?;
            }
            Message::User { content } => {
                map.serialize_entry("role", "user")?;
                map.serialize_entry("content", content)?;
            }
            Message::Assistant { content, tool_calls } => {
                map.serialize_entry("role", "assistant")?;
                map.serialize_entry("content", content)?;
                if !tool_calls.is_empty() {
                    let calls: Vec<serde_json::Value> = tool_calls
                        .iter()
                        .map(|c| {
                            serde_json::json!({
                                "id": c.id,
                                "type": "function",
                                "function": { "name": c.name, "arguments": c.arguments }
                            })
                        })
                        .collect();
                    map.serialize_entry("tool_calls", &calls)?;
                }
            }
            Message::Tool { call_id, name, content } => {
                map.serialize_entry("role", "tool")?;
                map.serialize_entry("tool_call_id", call_id)?;
                map.serialize_entry("name", name)?;
                map.serialize_entry("content", content)?;
            }
        }
        map.end()
    }
}

impl Message {
    /// Rough token estimate for the context ring (≈4 chars/token, good enough
    /// for a progress gauge; llama-server `/tokenize` is the exact answer).
    pub fn approx_tokens(&self) -> u32 {
        let chars = match self {
            Message::System { content } | Message::User { content } => content.len(),
            Message::Assistant {
                content, tool_calls, ..
            } => {
                content.as_deref().map_or(0, str::len)
                    + tool_calls
                        .iter()
                        .map(|c| c.name.len() + c.arguments.len())
                        .sum::<usize>()
            }
            Message::Tool { content, name, .. } => content.len() + name.len(),
        };
        (chars / 4) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assistant_tool_calls_use_openai_wire_shape() {
        let m = Message::Assistant {
            content: None,
            tool_calls: vec![ToolCall {
                id: "c1".into(),
                name: "run_terminal".into(),
                arguments: r#"{"command":"ls"}"#.into(),
            }],
        };
        let v = serde_json::to_value(&m).unwrap();
        assert_eq!(v["role"], "assistant");
        assert_eq!(v["tool_calls"][0]["type"], "function");
        assert_eq!(v["tool_calls"][0]["function"]["name"], "run_terminal");
        assert_eq!(v["tool_calls"][0]["function"]["arguments"], r#"{"command":"ls"}"#);
    }

    #[test]
    fn tool_result_uses_tool_call_id() {
        let m = Message::Tool {
            call_id: "c1".into(),
            name: "run_terminal".into(),
            content: "exit_code: 0".into(),
        };
        let v = serde_json::to_value(&m).unwrap();
        assert_eq!(v["role"], "tool");
        assert_eq!(v["tool_call_id"], "c1");
        assert_eq!(v["content"], "exit_code: 0");
    }
}
