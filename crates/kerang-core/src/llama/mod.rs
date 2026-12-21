//! llama.cpp integration points: how the built-in server is started and what
//! the chat-completion request looks like.
//!
//! Measured on the dev machine (see `kerang-core::model`): `-ngl 999 -fa on
//! -c 32768 -ctk q4_0 -ctv q4_0 -np 1 -b 2048 -ub 512 --jinja`, decode 47.5
//! tok/s. Build 11429 already parses Spark's tool calls natively, so the client
//! just reads the standard `tool_calls` field (assembling streamed argument
//! fragments is the driver's job).

pub mod request;
pub mod server;

pub use request::{ChatRequest, ChatResponse, Delta, StreamChunk, Usage};
pub use server::{ServerArgs, ServerConfig};
