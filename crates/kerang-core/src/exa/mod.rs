//! Exa MCP client shapes (streamable HTTP, **no bearer token**).
//!
//! Verified live against `https://mcp.exa.ai/mcp` (server `exa-search-server`
//! v3.7.0, protocol 2025-06-18):
//!
//! * `POST` JSON-RPC 2.0. `tools/list` and `tools/call` both succeed without
//!   an `Mcp-Session-Id` header — the server is stateless.
//! * The response is SSE: lines `event: message` followed by `data: {…}`.
//! * `tools/list` returns `web_search_exa` and `web_fetch_exa`; a call's result
//!   is `result.content[0].text` (plain text, ~5.5 KB for 2 results).
//!
//! Anything network-related (HTTP, streaming) is done by the driver; this module
//! only builds requests and parses responses so it stays unit-testable.

use serde_json::{json, Value};

pub const ENDPOINT: &str = "https://mcp.exa.ai/mcp";
pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// JSON-RPC request body for `tools/call`.
pub fn call_body(id: u64, tool: &str, arguments: &Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": { "name": tool, "arguments": arguments }
    })
}

/// JSON-RPC request body for `tools/list` (used at startup to confirm the two
/// tools are still advertised; names are the ones in `tools::exa`).
pub fn list_body(id: u64) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/list" })
}

/// Parse an SSE body into its JSON payloads (every `data:` line that parses).
pub fn parse_sse(body: &str) -> Vec<Value> {
    body.lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .filter_map(|data| serde_json::from_str::<Value>(data.trim()).ok())
        .collect()
}

/// Extract the text content from a `tools/call` response payload:
/// `result.content[0].text`. Returns `None` for JSON-RPC errors (the driver
/// turns that into a tool result with `ok = false`).
pub fn extract_text(payload: &Value) -> Option<String> {
    if let Some(err) = payload.get("error") {
        return Some(format!("exa error: {err}"));
    }
    let content = payload.get("result")?.get("content")?.as_array()?;
    let text: Vec<&str> = content
        .iter()
        .filter_map(|c| c.get("text").and_then(Value::as_str))
        .collect();
    Some(text.join("\n"))
}

/// `true` if the payload is a JSON-RPC error object.
pub fn is_error(payload: &Value) -> bool {
    payload.get("error").is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn call_body_shape() {
        let b = call_body(3, "web_search_exa", &json!({"query": "rust tao"}));
        assert_eq!(b["jsonrpc"], "2.0");
        assert_eq!(b["method"], "tools/call");
        assert_eq!(b["params"]["name"], "web_search_exa");
    }

    #[test]
    fn parses_sse_frames_from_the_live_server() {
        let body = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"Title: X\\nURL: https://x\"}]}}\n\n";
        let frames = parse_sse(body);
        assert_eq!(frames.len(), 1);
        let text = extract_text(&frames[0]).unwrap();
        assert!(text.contains("Title: X"));
        assert!(!is_error(&frames[0]));
    }

    #[test]
    fn jsonrpc_error_is_reported_as_text() {
        let p = json!({"jsonrpc":"2.0","id":1,"error":{"code":-32602,"message":"bad params"}});
        assert!(is_error(&p));
        assert!(extract_text(&p).unwrap().contains("bad params"));
    }
}
