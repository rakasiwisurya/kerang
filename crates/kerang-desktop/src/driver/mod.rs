//! The driver layer: everything that talks to the outside world.
//!
//! | file          | owns                                                      |
//! |---------------|-----------------------------------------------------------|
//! | `download.rs` | fetch + sha256-verify the built-in gguf (Model Manager)   |
//! | `server.rs`   | spawn + health-poll + stop the bundled llama-server       |
//! | `llama.rs`    | streaming `/v1/chat/completions` client, tool-call assembly |
//! | `terminal.rs` | `run_terminal` execution (`zsh -lc`, streamed lines)      |
//! | `exa.rs`      | Exa MCP HTTP transport (no bearer token)                  |
//! | `worker.rs`   | the actor + the turn loop (guardrails, approval, tools)   |

pub mod download;
pub mod exa;
pub mod llama;
pub mod server;
pub mod terminal;
pub mod worker;

pub use worker::Command;

/// Keeps child processes from flashing a console window.
#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
