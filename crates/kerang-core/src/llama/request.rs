//! Wire shapes of llama-server's OpenAI-compatible `/v1/chat/completions`.
//!
//! Only the fields Kerang actually sends/reads are modelled. `tool_calls`
//! arguments arrive as a JSON **string**; in streaming mode they arrive in
//! fragments (`"{"`, `"\"command\":"`, …) that the driver concatenates per
//! `index` before parsing.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::agent::Message;
use crate::hyperparams::HyperParameters;

#[derive(Debug, Clone, Serialize)]
pub struct ChatRequest {
    /// Always `builtin` — there is no model choice.
    pub model: &'static str,
    pub messages: Vec<Message>,
    pub tools: Vec<Value>,
    pub stream: bool,
    pub temperature: f32,
    pub top_p: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_k: Option<u32>,
    pub min_p: f32,
    pub repeat_penalty: f32,
    pub max_tokens: u32,
    /// Spark's template reads `enable_thinking` / `reasoning_effort` here.
    pub chat_template_kwargs: Value,
    /// Streamed responses only: ask llama-server to append a usage chunk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream_options: Option<Value>,
}

impl ChatRequest {
    pub const MODEL: &'static str = "spark";

    pub fn new(messages: Vec<Message>, tools: Vec<Value>, hp: &HyperParameters, stream: bool) -> Self {
        Self {
            model: Self::MODEL,
            messages,
            tools,
            stream,
            temperature: hp.temperature,
            top_p: hp.top_p,
            top_k: hp.top_k,
            min_p: hp.min_p,
            repeat_penalty: hp.repeat_penalty,
            max_tokens: hp.max_tokens,
            chat_template_kwargs: hp.thinking.as_template_kwarg(),
            stream_options: stream.then(|| serde_json::json!({ "include_usage": true })),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PromptTokensDetails {
    #[serde(default)]
    pub cached_tokens: u32,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Usage {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub total_tokens: u32,
    #[serde(default)]
    pub prompt_tokens_details: Option<PromptTokensDetails>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FunctionCall {
    pub name: String,
    pub arguments: String,
}

/// One entry of `delta.tool_calls` / `message.tool_calls`. Every field is
/// optional on the wire: in streaming mode only the first fragment carries
/// `id` and `name`, later ones only `function.arguments`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ResponseToolCall {
    pub id: String,
    pub index: u32,
    pub function: FunctionCall,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Delta {
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub reasoning_content: Option<String>,
    #[serde(default)]
    pub tool_calls: Vec<ResponseToolCall>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ChatResponseMessage {
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub reasoning_content: Option<String>,
    #[serde(default)]
    pub tool_calls: Vec<ResponseToolCall>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Choice {
    #[serde(default)]
    pub index: u32,
    #[serde(default)]
    pub message: ChatResponseMessage,
    #[serde(default)]
    pub delta: Option<Delta>,
    #[serde(default)]
    pub finish_reason: Option<String>,
}

/// Non-streaming response.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ChatResponse {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub choices: Vec<Choice>,
    #[serde(default)]
    pub usage: Option<Usage>,
}

/// One `data: {...}` frame of the SSE stream.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct StreamChunk {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub choices: Vec<Choice>,
    #[serde(default)]
    pub usage: Option<Usage>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_has_no_model_choice_field() {
        let req = ChatRequest::new(vec![], vec![], &HyperParameters::default(), true);
        let v = serde_json::to_value(&req).unwrap();
        assert_eq!(v["model"], "spark");
        assert_eq!(v["stream"], true);
        assert_eq!(v["chat_template_kwargs"]["reasoning_effort"], "low");
        assert!(v.get("min_p").is_some());
    }

    #[test]
    fn parses_tool_call_response() {
        let raw = r#"{
            "choices":[{"index":0,"finish_reason":"tool_calls","message":{
              "role":"assistant","content":null,
              "tool_calls":[{"id":"call1","function":{"name":"run_terminal","arguments":"{\"command\":\"ls -la\"}"}}]
            }}],
            "usage":{"prompt_tokens":120,"completion_tokens":20,"total_tokens":140}
        }"#;
        let r: ChatResponse = serde_json::from_str(raw).unwrap();
        let tc = &r.choices[0].message.tool_calls[0];
        assert_eq!(tc.function.name, "run_terminal");
        assert_eq!(tc.function.arguments, r#"{"command":"ls -la"}"#);
        assert_eq!(r.usage.unwrap().prompt_tokens, 120);
    }

    #[test]
    fn parses_stream_fragment() {
        let raw = r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"run_terminal","arguments":"{\"command\":"}}]}}]}"#;
        let c: StreamChunk = serde_json::from_str(raw).unwrap();
        let d = c.choices[0].delta.as_ref().unwrap();
        assert_eq!(d.tool_calls[0].function.arguments, r#"{"command":"#);
    }
}
