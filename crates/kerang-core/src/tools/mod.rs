//! The tool catalogue. Three tools, two kinds:
//!
//! | tool             | kind          | approval                   |
//! |------------------|---------------|----------------------------|
//! | `run_terminal`   | shell         | only when it writes        |
//! | `web_search_exa` | Exa MCP       | never (read-only, free)    |
//! | `web_fetch_exa`  | Exa MCP       | never (read-only, free)    |
//!
//! Schemas use the OpenAI "function" shape because they are passed straight to
//! llama-server's `/v1/chat/completions`; the Exa ones mirror the live
//! `tools/list` of `https://mcp.exa.ai/mcp` (v3.7.0, no bearer token).

pub mod approval;
pub mod exa;
pub mod run_terminal;
pub mod schema;

pub use approval::{ApprovalDecision, ApprovalPolicy};
pub use schema::{ToolKind, ToolSpec};

use serde_json::{json, Value};

/// Names used on the wire. Keep in one place — the driver matches on these.
pub const RUN_TERMINAL: &str = "run_terminal";
pub const WEB_SEARCH_EXA: &str = "web_search_exa";
pub const WEB_FETCH_EXA: &str = "web_fetch_exa";

/// The full tool list sent to the model.
pub fn catalogue() -> Vec<ToolSpec> {
    vec![run_terminal::spec(), exa::search_spec(), exa::fetch_spec()]
}

/// `tools: [...]` array for the chat-completion request body.
pub fn openai_tools() -> Vec<Value> {
    catalogue()
        .into_iter()
        .map(|s| {
            json!({
                "type": "function",
                "function": {
                    "name": s.name,
                    "description": s.description,
                    "parameters": s.parameters,
                }
            })
        })
        .collect()
}

/// True when the name belongs to the Exa MCP pair (the UI draws these with the
/// indigo glyph and without an approval gate).
pub fn is_exa(name: &str) -> bool {
    matches!(name, WEB_SEARCH_EXA | WEB_FETCH_EXA)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_tools_are_offered() {
        let names: Vec<_> = catalogue().into_iter().map(|s| s.name).collect();
        assert_eq!(names, vec![RUN_TERMINAL, WEB_SEARCH_EXA, WEB_FETCH_EXA]);
        assert_eq!(openai_tools().len(), 3);
    }

    #[test]
    fn openai_shape() {
        let tools = openai_tools();
        assert_eq!(tools[0]["type"], "function");
        assert_eq!(tools[0]["function"]["name"], RUN_TERMINAL);
        assert!(tools[0]["function"]["parameters"]["properties"]["command"].is_object());
    }
}
