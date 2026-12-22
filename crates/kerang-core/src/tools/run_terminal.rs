//! `run_terminal` — the only shell tool.
//!
//! Execution contract (implemented in the driver, `kerang-desktop`):
//! spawn `zsh -lc <command>` with `current_dir = workspace`, stream stdout and
//! stderr line-by-line to the UI, and report the real exit code. Never trust the
//! model's claim about what happened (see `agent::guardrails`).

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::schema::{ToolKind, ToolSpec};

pub const NAME: &str = super::RUN_TERMINAL;

/// Output kept per call; the rest is dropped and the tail is kept, because a
/// 1.7 B model cannot usefully read 200 KB of `cargo build` noise.
pub const MAX_OUTPUT_BYTES: usize = 24_000;

pub fn spec() -> ToolSpec {
    ToolSpec {
        name: NAME,
        description: if cfg!(windows) {
            "Run a Windows PowerShell command in the workspace. Use it to inspect files, \
             build, test, and edit the project. Commands that write to disk need the \
             user's approval first."
        } else {
            "Run a shell command in the workspace with zsh. Use it to inspect files, \
             build, test, and edit the project. Commands that write to disk need the \
             user's approval first."
        },
        parameters: json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": if cfg!(windows) { "The PowerShell command to run, e.g. `Get-ChildItem` or `cargo build --release`" } else { "The zsh command to run, e.g. `ls -la` or `cargo build --release`" }
                },
                "timeout_s": {
                    "type": "integer",
                    "description": "Optional timeout in seconds (default 120)",
                    "minimum": 1,
                    "maximum": 900
                }
            },
            "required": ["command"]
        }),
        kind: ToolKind::Terminal,
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RunTerminalArgs {
    pub command: String,
    #[serde(default)]
    pub timeout_s: Option<u32>,
}

impl RunTerminalArgs {
    pub fn timeout_or_default(&self) -> u32 {
        self.timeout_s.unwrap_or(120).clamp(1, 900)
    }
}

/// Truncate tool output to the tail, prefixing a marker the model can see.
pub fn truncate_tail(output: &str, max_bytes: usize) -> String {
    if output.len() <= max_bytes {
        return output.to_string();
    }
    let mut start = output.len() - max_bytes;
    while start < output.len() && !output.is_char_boundary(start) {
        start += 1;
    }
    let dropped = start;
    format!("…[{dropped} bytes dropped]…\n{}", &output[start..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_requires_command() {
        let s = spec();
        assert_eq!(s.kind, ToolKind::Terminal);
        assert_eq!(s.parameters["required"][0], "command");
    }

    #[test]
    fn args_default_and_clamp() {
        let a: RunTerminalArgs = serde_json::from_str(r#"{"command":"ls"}"#).unwrap();
        assert_eq!(a.timeout_or_default(), 120);
        let b: RunTerminalArgs =
            serde_json::from_str(r#"{"command":"ls","timeout_s":99999}"#).unwrap();
        assert_eq!(b.timeout_or_default(), 900);
    }

    #[test]
    fn truncation_keeps_tail_and_utf8() {
        let big = "é".repeat(100);
        let t = truncate_tail(&big, 41);
        assert!(t.contains("bytes dropped"));
        assert!(t.is_char_boundary(0));
        assert!(t.ends_with('é'));
    }
}
