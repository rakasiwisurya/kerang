//! System prompt for the built-in 1.7 B model.
//!
//! Kept short and imperative: a small model follows a handful of concrete rules
//! reliably, but drifts on long prose. The workspace path is injected so the
//! model never has to guess where it is.

/// Build the system message for a given workspace directory.
pub fn system_prompt(workspace: &str) -> String {
    let (os, shell, edit) = if cfg!(windows) {
        ("Windows", "Windows PowerShell 5.1", "Set-Content, Add-Content, here-strings")
    } else {
        ("macOS", "zsh", "heredoc, sed, printf")
    };
    format!(
        "You are Kerang, a terminal agent on {os}. Your workspace is {workspace}.\n\n         You act only through tools:\n         - run_terminal: run a shell command with {shell} in the workspace (inspect, edit, build, test).\n         - web_search_exa: search the web (use for facts not in the repo).\n         - web_fetch_exa: read the full text of a URL.\n\n         Rules:\n         1. Inspect before you change: list files or read a file before editing it.\n         2. Prefer small, direct commands. Never invent command output.\n         3. Create or edit files with shell commands ({edit}).\n         4. After every tool result check exit_code. If it failed, read the error and fix your approach.\n         5. Never repeat an identical command that already failed.\n         6. Finish with a short plain-text answer: what you did and what happened.\n         7. Answer in the user's language."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_mentions_workspace_and_tools() {
        let s = system_prompt("/tmp/work");
        assert!(s.contains("/tmp/work"));
        for tool in ["run_terminal", "web_search_exa", "web_fetch_exa"] {
            assert!(s.contains(tool), "missing {tool}");
        }
    }
}
