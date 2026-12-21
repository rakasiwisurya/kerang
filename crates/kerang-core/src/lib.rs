//! kerang-core — pure domain logic for Kerang.
//!
//! No windowing, no webview, no OS-specific code lives here. Everything in this
//! crate is deterministic and unit-testable, so the desktop shell
//! (`kerang-desktop`) and any future front-end (CLI, tests) share one source of
//! truth.
//!
//! Module map (add features *inside* the matching module, never in `main.rs`):
//!
//! | module          | owns                                                      |
//! |-----------------|-----------------------------------------------------------|
//! | [`model`]       | the one built-in model (fixed, not user-selectable)       |
//! | [`hyperparams`] | sampling + thinking settings exposed in the inspector     |
//! | [`agent`]       | messages, session state, loop guardrails                  |
//! | [`tools`]       | tool catalogue + approval policy (`run_terminal`, exa)    |
//! | [`llama`]       | llama-server process args + chat-completion request shape |
//! | [`exa`]         | Exa MCP (streamable HTTP, no bearer) request shape        |

pub mod agent;
pub mod exa;
pub mod hyperparams;
pub mod llama;
pub mod model;
pub mod tools;
