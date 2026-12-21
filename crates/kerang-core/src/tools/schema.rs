//! Shared shape for a tool definition.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolKind {
    /// Shell command through `run_terminal`.
    Terminal,
    /// Read-only Exa MCP tool (`web_search_exa`, `web_fetch_exa`).
    Mcp,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    /// JSON Schema for the arguments object.
    pub parameters: Value,
    pub kind: ToolKind,
}
