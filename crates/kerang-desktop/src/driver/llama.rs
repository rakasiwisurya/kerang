//! Streaming client for llama-server's `/v1/chat/completions`.
//!
//! Reads SSE frames (`data: {...}` / `data: [DONE]`), assembles streamed
//! `tool_calls` fragments per `index` (the server splits `arguments` into many
//! chunks: `"{"`, `"\"command\":"`, …), and reports everything through
//! [`TurnOutcome`].
//!
//! Reasoning text (`delta.reasoning_content`) is counted in tokens but not
//! surfaced — the UI only shows a "thinking" indicator.


use futures_util::StreamExt;
use kerang_core::agent::{Message, ToolCall};
use kerang_core::hyperparams::HyperParameters;
use kerang_core::llama::request::{ChatRequest, StreamChunk};
use serde_json::Value;
use tokio::sync::watch;

/// What one model turn produced.
#[derive(Debug, Default)]
pub struct TurnOutcome {
    /// Assistant text (markdown-ish; the UI renders inline code/emphasis).
    pub text: String,
    /// Assembled tool calls, in `index` order.
    pub tool_calls: Vec<ToolCall>,
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub cached_tokens: u32,
    pub reasoning_tokens: u32,
    pub finish_reason: String,
    /// True when the user hit Stop mid-stream (partial text is still in `text`).
    pub stopped: bool,
}

/// Callbacks for a streaming turn. `on_delta` gets assistant text chunks,
/// `on_reasoning` a running token estimate (~4 chars/token).
pub struct TurnSink<'a> {
    pub on_delta: &'a mut (dyn FnMut(&str) + Send),
    pub on_reasoning: &'a mut (dyn FnMut(u32) + Send),
}

#[derive(Default)]
struct PartialCall {
    id: String,
    name: String,
    arguments: String,
}

/// Run one streaming chat completion. Returns the assembled outcome.
pub async fn stream_chat(
    client: &reqwest::Client,
    base_url: &str,
    messages: &[Message],
    tools: &[Value],
    hp: &HyperParameters,
    sink: TurnSink<'_>,
    stop: &watch::Receiver<bool>,
) -> Result<TurnOutcome, String> {
    let req = ChatRequest::new(messages.to_vec(), tools.to_vec(), hp, true);
    let url = format!("{base_url}/v1/chat/completions");

    let mut stop = stop.clone();
    // Prefill of a long context can take 10s+ before the first byte; let Stop
    // abort the wait instead of blocking on `send()`.
    let resp = tokio::select! {
        biased;
        _ = stop.changed() => {
            return Ok(TurnOutcome { stopped: true, ..TurnOutcome::default() });
        }
        r = client.post(&url).json(&req).send() => r.map_err(|e| format!("llama-server request failed: {e}"))?,
    };

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(format!("llama-server {status}: {}", body.chars().take(400).collect::<String>()));
    }

    let mut outcome = TurnOutcome::default();
    let mut partials: Vec<PartialCall> = Vec::new();
    let mut reasoning_chars: usize = 0;
    let mut last_reasoning_report = 0u32;
    let mut buf = String::new();
    let mut stream = resp.bytes_stream();

    loop {
        if *stop.borrow() {
            outcome.stopped = true;
            break;
        }
        let chunk = tokio::select! {
            biased;
            _ = stop.changed() => {
                outcome.stopped = true;
                break;
            }
            next = stream.next() => match next {
                Some(c) => c,
                None => break,
            },
        };
        let chunk = chunk.map_err(|e| format!("stream read: {e}"))?;
        buf.push_str(&String::from_utf8_lossy(&chunk));

        // SSE frames are separated by a blank line; process complete lines.
        while let Some(pos) = buf.find('\n') {
            let line = buf[..pos].trim().to_string();
            buf.drain(..=pos);
            let Some(data) = line.strip_prefix("data:") else { continue };
            let data = data.trim();
            if data.is_empty() {
                continue;
            }
            if data == "[DONE]" {
                continue;
            }

            let parsed: StreamChunk = match serde_json::from_str(data) {
                Ok(p) => p,
                Err(_) => continue, // keep-alive or unknown frame
            };

            if let Some(u) = parsed.usage {
                outcome.prompt_tokens = u.prompt_tokens;
                outcome.completion_tokens = u.completion_tokens;
                outcome.cached_tokens = u
                    .prompt_tokens_details
                    .map(|d| d.cached_tokens)
                    .unwrap_or(0);
            }

            for choice in parsed.choices {
                if let Some(reason) = choice.finish_reason {
                    outcome.finish_reason = reason;
                }
                let Some(delta) = choice.delta else { continue };

                if let Some(r) = delta.reasoning_content {
                    reasoning_chars += r.len();
                    let tokens = (reasoning_chars / 4) as u32;
                    if tokens >= last_reasoning_report + 4 {
                        last_reasoning_report = tokens;
                        outcome.reasoning_tokens = tokens;
                        (sink.on_reasoning)(tokens);
                    }
                }
                if let Some(text) = delta.content {
                    if !text.is_empty() {
                        outcome.text.push_str(&text);
                        (sink.on_delta)(&text);
                    }
                }
                for tc in delta.tool_calls {
                    let idx = tc.index as usize;
                    while partials.len() <= idx {
                        partials.push(PartialCall::default());
                    }
                    let slot = &mut partials[idx];
                    if !tc.id.is_empty() {
                        slot.id = tc.id;
                    }
                    if !tc.function.name.is_empty() {
                        slot.name.push_str(&tc.function.name);
                    }
                    slot.arguments.push_str(&tc.function.arguments);
                }
            }
        }
    }

    outcome.reasoning_tokens = (reasoning_chars / 4) as u32;
    outcome.tool_calls = partials
        .into_iter()
        .filter(|p| !p.name.is_empty())
        .map(|p| ToolCall {
            id: p.id,
            name: p.name,
            arguments: p.arguments,
        })
        .collect();

    Ok(outcome)
}
