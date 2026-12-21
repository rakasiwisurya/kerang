//! Webview ⇄ Rust protocol.
//!
//! One JSON object per IPC message, discriminated by `"type"`:
//!
//! * **JS → Rust** ([`ClientMsg`]): what the page asks the shell to do.
//! * **Rust → JS** ([`HostEvent`]): what the shell pushes into
//!   `window.kerang.receive(...)` (see `ui/app.js`).
//!
//! Keep the two enums the single list of message kinds — adding a feature means
//! adding a variant here and a `match` arm in `main.rs`, nothing else.

use kerang_core::agent::store::{self, HistoryBlock, SessionSummary};
use kerang_core::agent::AgentSession;
use kerang_core::hyperparams::HyperParameters;
use serde::{Deserialize, Serialize};

/// Event delivered to the tao event loop. Anything from another thread
/// (the IPC handler, the driver's tokio runtime) comes through here.
#[derive(Debug, Clone)]
pub enum UserEvent {
    Client(ClientMsg),
    Host(HostEvent),
}

/// Messages the page sends through `window.ipc.postMessage(...)`.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMsg {
    /// Page is booted and has registered its listener; reply with [`HostEvent::Boot`].
    Ready,
    /// Titlebar was pressed (transparent titlebar): start a native window drag.
    DragWindow,
    /// User submitted a prompt from the composer.
    Prompt { text: String },
    /// User hit Stop: cancel the running turn (model stream, tool, approval gate).
    Stop,
    /// User answered an approval gate.
    Approval { call_id: String, approved: bool },
    /// User started a fresh session.
    NewSession,
    /// User picked another conversation from the sidebar.
    SwitchSession { id: String },
    /// Inspector hyperparameters were edited (auto-save).
    SetHyperParams { hyperparams: HyperParameters },
}

/// Messages the shell evaluates in the page as
/// `window.kerang.receive(<json>)`.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HostEvent {
    /// Initial state: workspace path, hyperparameters, built-in model, the
    /// restored (or fresh) conversation, and the sidebar session list.
    Boot {
        workspace: String,
        hyperparams: HyperParameters,
        model: String,
        session_id: String,
        title: String,
        history: Vec<HistoryBlock>,
        prompt_tokens: u32,
        context_tokens: u32,
        sessions: Vec<SessionSummary>,
        /// Dev/e2e only (`KERANG_AUTOPROMPT`): the UI submits this text right
        /// after boot, as if the user had typed it.
        #[serde(skip_serializing_if = "Option::is_none")]
        autoprompt: Option<String>,
    },
    /// Model server lifecycle: `starting` → `ready` (or `error`).
    Status { state: String, detail: String },
    /// Model manager progress: `checking` → (`adopting` | `downloading` →
    /// `verifying`) → `ready`, or `error`.
    Download {
        state: String,
        received: u64,
        total: u64,
        speed_bps: u64,
        eta_secs: u64,
        detail: String,
    },
    /// A user prompt started a new agent turn.
    TurnStarted { turn: u32 },
    /// Reasoning streamed by the model (running estimate in tokens).
    Reasoning { tokens: u32 },
    /// Answer text chunk (`text` may contain several tokens).
    Delta { text: String },
    /// A tool call started executing.
    ToolStarted { call_id: String, name: String, args: String },
    /// Output from a running tool (may contain several lines).
    ToolOutput { call_id: String, text: String },
    /// A tool call finished. `exit_code` is `None` for non-shell tools.
    ToolDone {
        call_id: String,
        ok: bool,
        exit_code: Option<i32>,
        duration_ms: u64,
        note: Option<String>,
    },
    /// `run_terminal` wants to write; show the approval gate.
    ApprovalRequested { call_id: String, command: String, hint: String },
    /// The user answered the gate.
    ApprovalResolved { call_id: String, approved: bool },
    /// The turn finished: context ring + status bar update.
    TurnDone {
        used_tokens: u32,
        context_tokens: u32,
        cached_tokens: u32,
        session_id: String,
        finish: String,
    },
    /// System-level note shown in the feed (guardrail, empty answer, …).
    Notice { text: String },
    /// Transient corner notification (model lifecycle, busy, …) — never in the feed.
    Toast { text: String, kind: String },
    /// Fatal-for-this-turn error.
    Error { message: String },
    /// A conversation was opened (created or restored from disk): the feed
    /// redraws from `history`.
    SessionOpened {
        session_id: String,
        title: String,
        history: Vec<HistoryBlock>,
        prompt_tokens: u32,
        context_tokens: u32,
    },
    /// The sidebar list changed (first prompt renamed a session, a turn was
    /// saved, a session was created or restored).
    Sessions { sessions: Vec<SessionSummary> },
}

impl HostEvent {
    pub fn boot(workspace: String, session: &AgentSession, sessions: Vec<SessionSummary>) -> Self {
        HostEvent::Boot {
            workspace,
            hyperparams: HyperParameters::default(),
            model: "built-in".to_string(),
            session_id: session.id.0.clone(),
            title: session.title.clone(),
            history: store::history_blocks(session),
            prompt_tokens: session.prompt_tokens,
            context_tokens: session.context_tokens,
            sessions,
            autoprompt: std::env::var("KERANG_AUTOPROMPT").ok().filter(|s| !s.trim().is_empty()),
        }
    }
}
