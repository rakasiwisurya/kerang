//! Agent loop: message log, session bookkeeping, guardrails.
//!
//! The loop itself is driven by `kerang-desktop` (it needs async HTTP to
//! llama-server and to Exa); everything it *decides* lives here so it can be
//! tested without a model.
//!
//! ```text
//! user prompt ─▶ AgentSession::begin_turn
//!                     │
//!        llama-server chat completion (tools = tools::catalogue())
//!                     │
//!             tool_calls? ──no──▶ done
//!                     │yes
//!           Guardrails::check_call ──blocked──▶ tool result = "duplicate…"
//!                     │ok
//!       tools::approval_needed? ──yes──▶ ask UI gate ─▶ approved? ─▶ run
//!                     │no
//!                 run tool ─▶ push result ─▶ next turn
//! ```

pub mod guardrails;
pub mod message;
pub mod prompt;
pub mod session;
pub mod store;

pub use guardrails::{Guardrails, Limits, TurnVerdict};
pub use message::{Message, Role, ToolCall, ToolResult};
pub use session::{AgentSession, SessionId, UNTITLED};
