//! One conversation ("session" in the sidebar): the message log plus the loop
//! bookkeeping the driver needs. Serialises to/from JSON so sessions can be
//! persisted to `~/Library/Application Support/Kerang/sessions/.

use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

use super::message::{Message, ToolCall, ToolResult};

/// Title of a conversation before its first prompt gives it a real one.
pub const UNTITLED: &str = "New session";

/// Short, human-readable id shown in the status bar (`session kerang-7f3a`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SessionId(pub String);

impl SessionId {
    /// Generate `kerang-<8 hex>` from the current time + pid + a counter.
    pub fn generate(seq: u64) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let mut x = nanos ^ (std::process::id() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        x ^= seq.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        // splitmix64 finaliser
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        x ^= x >> 31;
        SessionId(format!("kerang-{:08x}", (x & 0xffff_ffff) as u32))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSession {
    pub id: SessionId,
    pub title: String,
    pub messages: Vec<Message>,
    /// Tokens the last completion reported for the prompt (context ring).
    pub prompt_tokens: u32,
    /// Context window, from `model::builtin().context_tokens` (snapshot for UI).
    pub context_tokens: u32,
    pub created_ms: u64,
}

impl AgentSession {
    pub fn new(title: impl Into<String>, context_tokens: u32) -> Self {
        Self {
            id: SessionId::generate(0),
            title: title.into(),
            messages: Vec::new(),
            prompt_tokens: 0,
            context_tokens,
            created_ms: now_ms(),
        }
    }

    pub fn push(&mut self, message: Message) {
        self.messages.push(message);
    }

    pub fn push_user(&mut self, text: impl Into<String>) {
        self.messages.push(Message::User { content: text.into() });
    }

    pub fn push_tool_result(&mut self, result: &ToolResult) {
        self.messages.push(Message::Tool {
            call_id: result.call_id.clone(),
            name: result.name.clone(),
            content: render_tool_result(result),
        });
    }

    /// Rough context usage for the ring: sum of per-message estimates.
    pub fn approx_tokens(&self) -> u32 {
        self.messages.iter().map(Message::approx_tokens).sum()
    }

    /// `true` once history is big enough that the driver should compact
    /// (keeps the last few exchanges). Threshold from the mockup: 28k / 32k.
    pub fn needs_compaction(&self) -> bool {
        self.approx_tokens() >= self.context_tokens * 28 / 32
    }

    pub fn last_assistant_tool_calls(&self) -> Option<&[ToolCall]> {
        match self.messages.last() {
            Some(Message::Assistant { tool_calls, .. }) if !tool_calls.is_empty() => Some(tool_calls),
            _ => None,
        }
    }
}

/// The text handed back to the model for a tool result. Exit code is explicit
/// so the model can tell success from failure without interpreting the body.
pub fn render_tool_result(result: &ToolResult) -> String {
    format!(
        "exit_code: {}\nduration_ms: {}\n---\n{}",
        if result.ok { 0 } else { 1 },
        result.duration_ms,
        result.output
    )
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_id_shape() {
        let a = SessionId::generate(1);
        let b = SessionId::generate(2);
        assert!(a.0.starts_with("kerang-"));
        assert_eq!(a.0.len(), "kerang-".len() + 8);
        assert_ne!(a, b);
    }

    #[test]
    fn tool_result_is_rendered_with_exit_code() {
        let r = ToolResult {
            call_id: "c1".into(),
            name: "run_terminal".into(),
            ok: false,
            output: "permission denied".into(),
            duration_ms: 12,
        };
        let text = render_tool_result(&r);
        assert!(text.starts_with("exit_code: 1"));
        assert!(text.contains("permission denied"));
    }

    #[test]
    fn compaction_threshold_at_28k_of_32k() {
        let mut s = AgentSession::new("t", 32_768);
        s.push(Message::User {
            content: "x".repeat(4 * 30_000),
        });
        assert!(s.approx_tokens() > 28_000);
        assert!(s.needs_compaction());
    }

    #[test]
    fn round_trips_through_json() {
        let mut s = AgentSession::new("Cargo crate → macOS app", 32_768);
        s.push_user("hi");
        let json = serde_json::to_string(&s).unwrap();
        let back: AgentSession = serde_json::from_str(&json).unwrap();
        assert_eq!(back.messages.len(), 1);
        assert_eq!(back.id, s.id);
    }
}
