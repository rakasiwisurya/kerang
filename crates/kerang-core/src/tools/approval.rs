//! Approval gate: which `run_terminal` commands must wait for the user.
//!
//! Read-only commands run immediately; anything that can write to disk, delete,
//! install, or change git state needs an explicit Approve in the UI. Exa tools
//! are always read-only and never gated.
//!
//! The list is deliberately conservative and easy to extend — add a predicate
//! here, add a case in the tests.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApprovalDecision {
    /// Run it straight away (read-only).
    AutoApprove,
    /// Show the approval card; the driver waits for `Approve` / `Deny`.
    Ask,
}

#[derive(Debug, Clone, Default)]
pub struct ApprovalPolicy {
    /// Extra command prefixes considered read-only (escape hatch for tests).
    pub allow_prefixes: Vec<String>,
}

/// Commands that only read. Multi-word entries must match as a prefix
/// (`git status`, `sed -n`); single words match the command's leading word.
/// `cargo`/`rustc` are absent on purpose: `cargo test` writes `./target` and
/// `rustc foo.rs` writes a binary — those go through the gate.
const READ_ONLY: &[&str] = &[
    "ls", "pwd", "cat", "head", "tail", "wc", "rg", "grep", "fd", "find", "tree", "stat", "file",
    "du", "df", "echo", "printf", "which", "type", "uname", "whoami", "date", "env", "printenv",
    "sw_vers", "rustc -V", "rustc --version", "cargo --version", "git status", "git log",
    "git diff", "git branch", "git show", "sed -n", "awk",
];

/// Substrings that always mean "this writes" even if the prefix looks benign.
const WRITES: &[&str] = &[
    ">", ">>", " | tee", "rm ", "mv ", "cp ", "mkdir", "rmdir", "touch ", "chmod", "chown",
    "git apply", "git commit", "git push", "git reset", "git checkout", "git restore", "git add",
    "cargo build", "cargo install", "cargo publish", "cargo add", "cargo remove", "cargo fmt",
    "git restore", "install ", "npm install", "pnpm add", "brew install", "pip install",
    "sed -i", "perl -i", "dd ", "ln -s", "truncate", "sudo ",
];

impl ApprovalPolicy {
    pub fn classify(&self, command: &str) -> ApprovalDecision {
        let cmd = command.trim();

        // Explicit write markers win over any read-only prefix (`cat > file`,
        // `cargo build`, `git commit`, `ls | tee x`).
        // PowerShell can hide a write behind chaining or a subexpression
        // (`ls; ri x`, `echo (Remove-Item x)`), so any of those asks.
        let compound = cfg!(windows) && cmd.contains([';', '|', '&', '(', '{', '$', '`', '\n', '\r']);
        if compound || WRITES.iter().any(|w| cmd.contains(w)) {
            return ApprovalDecision::Ask;
        }

        let first = cmd.split_whitespace().next().unwrap_or("");
        let base = first.rsplit('/').next().unwrap_or(first);
        // A read-only entry matches either the command's leading word (`ls …`)
        // or a multi-word prefix (`git status`, `sed -n …`).
        let is_read = READ_ONLY.iter().any(|r| match r.split_once(' ') {
            Some((head, tail)) => {
                base == head && cmd.strip_prefix(head).is_some_and(|rest| rest.trim_start().starts_with(tail))
            }
            None => base == *r,
        }) || self.allow_prefixes.iter().any(|p| cmd.starts_with(p.as_str()));

        if is_read {
            ApprovalDecision::AutoApprove
        } else {
            // Unknown commands are gated: safer to ask than to guess.
            ApprovalDecision::Ask
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_commands_auto_approve() {
        let p = ApprovalPolicy::default();
        for c in ["ls -la", "pwd", "cat Cargo.toml", "rg -n vibrancy src/", "git status", "rustc -V", "uname -m"] {
            assert_eq!(p.classify(c), ApprovalDecision::AutoApprove, "{c}");
        }
    }

    #[test]
    fn writes_always_ask() {
        let p = ApprovalPolicy::default();
        for c in [
            "cat > NOTES.md <<'EOF'",
            "cargo build --release",
            "rm -rf target",
            "git commit -m x",
            "ls | tee out.txt",
            "mv a b",
            "sed -i '' s/a/b/ x.txt",
        ] {
            assert_eq!(p.classify(c), ApprovalDecision::Ask, "{c}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn powershell_compounds_ask() {
        let p = ApprovalPolicy::default();
        for c in ["ls; ri x", "ls | Remove-Item", "echo (Remove-Item x)", "ls\nri x", "cat $(ri x)"] {
            assert_eq!(p.classify(c), ApprovalDecision::Ask, "{c}");
        }
    }

    #[test]
    fn unknown_command_is_gated() {
        let p = ApprovalPolicy::default();
        assert_eq!(p.classify("./scripts/setup.sh"), ApprovalDecision::Ask);
    }
}
