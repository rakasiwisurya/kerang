//! Exa MCP tools — `web_search_exa` and `web_fetch_exa`.
//!
//! Transport: streamable HTTP `POST https://mcp.exa.ai/mcp`, **no bearer
//! token** (the server is stateless: `tools/list` and `tools/call` work without
//! `Mcp-Session-Id`). Responses are SSE: `event: message` + `data: {...}` lines.
//! See [`crate::exa`].

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::schema::{ToolKind, ToolSpec};

pub const NAME_SEARCH: &str = super::WEB_SEARCH_EXA;
pub const NAME_FETCH: &str = super::WEB_FETCH_EXA;

pub fn search_spec() -> ToolSpec {
    ToolSpec {
        name: NAME_SEARCH,
        description: "Search the web for any topic and get clean, ready-to-use content. Best \
                      for current information, news, facts, people, companies, or answering \
                      questions about any topic. Returns clean text content from top results.",
        parameters: json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Natural-language search query — describe the ideal page, not keywords"
                },
                "numResults": {
                    "type": "integer",
                    "description": "How many results to return (1–10, default 5)",
                    "minimum": 1,
                    "maximum": 10
                },
                "objective": {
                    "type": "string",
                    "description": "Optional: what the results are for, helps relevance"
                }
            },
            "required": ["query"]
        }),
        kind: ToolKind::Mcp,
    }
}

pub fn fetch_spec() -> ToolSpec {
    ToolSpec {
        name: NAME_FETCH,
        description: "Fetch and read the full text of pages at the given URLs. Use after \
                      web_search_exa when a result's highlights are not enough.",
        parameters: json!({
            "type": "object",
            "properties": {
                "urls": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "URLs to fetch"
                },
                "maxCharacters": {
                    "type": "integer",
                    "description": "Maximum characters to read per page (default 3000)"
                },
                "offset": {
                    "type": "integer",
                    "description": "Character offset to start reading from (for long pages)"
                }
            },
            "required": ["urls"]
        }),
        kind: ToolKind::Mcp,
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SearchArgs {
    pub query: String,
    #[serde(alias = "numResults", alias = "num_results")]
    pub num_results: Option<u32>,
    pub objective: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FetchArgs {
    pub urls: Vec<String>,
    #[serde(alias = "maxCharacters", alias = "max_characters")]
    pub max_characters: Option<u32>,
    pub offset: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specs_are_exa_kind_and_read_only() {
        assert_eq!(search_spec().kind, ToolKind::Mcp);
        assert_eq!(fetch_spec().kind, ToolKind::Mcp);
        assert_eq!(search_spec().parameters["required"][0], "query");
        assert_eq!(fetch_spec().parameters["required"][0], "urls");
    }

    #[test]
    fn accepts_both_camel_and_snake_case() {
        let a: SearchArgs = serde_json::from_str(r#"{"query":"x","numResults":3}"#).unwrap();
        let b: SearchArgs = serde_json::from_str(r#"{"query":"x","num_results":3}"#).unwrap();
        assert_eq!(a.num_results, b.num_results);
    }
}
