//! Exa MCP transport: `POST https://mcp.exa.ai/mcp` with JSON-RPC 2.0, no
//! bearer token. The server is stateless and answers as SSE; `kerang_core::exa`
//! has the body builders and the parser, this file only does the HTTP.
//!
//! Verified live: `web_search_exa` and `web_fetch_exa` both return
//! `result.content[0].text` (see `/tmp/exa_call.txt` during development).

use kerang_core::exa;
use serde_json::Value;

const TIMEOUT_SECS: u64 = 45;

pub struct ExaClient {
    client: reqwest::Client,
    next_id: std::sync::atomic::AtomicU64,
}

impl Default for ExaClient {
    fn default() -> Self {
        Self::new()
    }
}

impl ExaClient {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(TIMEOUT_SECS))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            client,
            next_id: std::sync::atomic::AtomicU64::new(1),
        }
    }

    /// Call one Exa tool. Returns the text body on success, `Err(message)` on
    /// network/HTTP/JSON-RPC failure — the driver reports it to the model with
    /// `ok=false` so the loop can recover instead of looping.
    pub async fn call(&self, tool: &str, arguments: &Value) -> Result<String, String> {
        let id = self
            .next_id
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let body = exa::call_body(id, tool, arguments);

        let resp = self
            .client
            .post(exa::ENDPOINT)
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", exa::PROTOCOL_VERSION)
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("exa request failed: {e}"))?;

        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!(
                "exa HTTP {status}: {}",
                text.chars().take(300).collect::<String>()
            ));
        }

        // Normalise CRLF so the shared line-based parser works.
        let normalized = text.replace("\r\n", "\n");
        let frames = exa::parse_sse(&normalized);
        let payload = frames
            .into_iter()
            .find(|f| f.get("result").is_some() || f.get("error").is_some())
            .ok_or_else(|| {
                format!(
                    "exa returned no JSON-RPC payload: {}",
                    text.chars().take(200).collect::<String>()
                )
            })?;

        if exa::is_error(&payload) {
            return Err(exa::extract_text(&payload).unwrap_or_else(|| "exa error".into()));
        }
        exa::extract_text(&payload).ok_or_else(|| "exa response had no text content".into())
    }
}
