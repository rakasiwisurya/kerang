//! Session persistence + the read-only history view the sidebar and the chat
//! feed rebuild from.
//!
//! One JSON file per conversation in
//! `~/Library/Application Support/Kerang/sessions/<id>.json`.
//!
//! The file has its own message shape ([`StoredMessage`]) because [`Message`]
//! serialises in the OpenAI wire shape llama-server expects (see
//! `message.rs`) — lossy for our own round-trip (`tool_call_id` vs `call_id`,
//! nested `function` object, …).

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::message::{Message, ToolCall};
use super::session::{AgentSession, SessionId, UNTITLED};

pub const FILE_VERSION: u32 = 1;

/// One row in the sidebar session list.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionSummary {
    pub id: String,
    pub title: String,
    pub updated_ms: u64,
    pub messages: u32,
}

/// Everything the chat feed needs to redraw a conversation from disk.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HistoryBlock {
    User { text: String },
    Assistant { text: String },
    Tool {
        call_id: String,
        name: String,
        /// Command / query line shown in the card header.
        args: String,
        output: String,
        ok: bool,
        /// `None` when the call never ran (denied by the user, blocked, bad args).
        exit_code: Option<i32>,
        duration_ms: u64,
    },
}

/// On-disk record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredSession {
    pub version: u32,
    pub id: SessionId,
    pub title: String,
    pub prompt_tokens: u32,
    pub context_tokens: u32,
    pub created_ms: u64,
    pub updated_ms: u64,
    pub messages: Vec<StoredMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum StoredMessage {
    System {
        content: String,
    },
    User {
        content: String,
    },
    Assistant {
        #[serde(default)]
        content: Option<String>,
        #[serde(default)]
        tool_calls: Vec<ToolCall>,
    },
    Tool {
        call_id: String,
        name: String,
        content: String,
    },
}

impl From<&Message> for StoredMessage {
    fn from(m: &Message) -> Self {
        match m {
            Message::System { content } => StoredMessage::System { content: content.clone() },
            Message::User { content } => StoredMessage::User { content: content.clone() },
            Message::Assistant { content, tool_calls } => StoredMessage::Assistant {
                content: content.clone(),
                tool_calls: tool_calls.clone(),
            },
            Message::Tool { call_id, name, content } => StoredMessage::Tool {
                call_id: call_id.clone(),
                name: name.clone(),
                content: content.clone(),
            },
        }
    }
}

impl From<&StoredMessage> for Message {
    fn from(m: &StoredMessage) -> Self {
        match m {
            StoredMessage::System { content } => Message::System { content: content.clone() },
            StoredMessage::User { content } => Message::User { content: content.clone() },
            StoredMessage::Assistant { content, tool_calls } => Message::Assistant {
                content: content.clone(),
                tool_calls: tool_calls.clone(),
            },
            StoredMessage::Tool { call_id, name, content } => Message::Tool {
                call_id: call_id.clone(),
                name: name.clone(),
                content: content.clone(),
            },
        }
    }
}

pub fn session_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.json"))
}

/// Write the session atomically (tmp file + rename) and stamp `updated_ms`.
pub fn save(dir: &Path, session: &AgentSession) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let record = StoredSession {
        version: FILE_VERSION,
        id: session.id.clone(),
        title: session.title.clone(),
        prompt_tokens: session.prompt_tokens,
        context_tokens: session.context_tokens,
        created_ms: session.created_ms,
        updated_ms: now_ms(),
        messages: session.messages.iter().map(StoredMessage::from).collect(),
    };
    let json = serde_json::to_vec_pretty(&record).map_err(io::Error::other)?;
    let final_path = session_path(dir, &session.id.0);
    let tmp = dir.join(format!(".{}.tmp", session.id.0));
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &final_path)
}

pub fn load(dir: &Path, id: &str) -> Option<AgentSession> {
    let raw = std::fs::read(session_path(dir, id)).ok()?;
    let rec: StoredSession = serde_json::from_slice(&raw).ok()?;
    Some(AgentSession {
        id: rec.id,
        title: rec.title,
        messages: rec.messages.iter().map(Message::from).collect(),
        prompt_tokens: rec.prompt_tokens,
        context_tokens: rec.context_tokens,
        created_ms: rec.created_ms,
    })
}

/// Every readable session file, newest first. Bad/foreign files are skipped.
pub fn list(dir: &Path) -> Vec<SessionSummary> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = std::fs::read(&path) else { continue };
        let Ok(rec) = serde_json::from_slice::<StoredSession>(&raw) else { continue };
        out.push(SessionSummary {
            id: rec.id.0,
            title: rec.title,
            updated_ms: rec.updated_ms,
            messages: rec.messages.len() as u32,
        });
    }
    out.sort_by(|a, b| b.updated_ms.cmp(&a.updated_ms).then_with(|| a.id.cmp(&b.id)));
    out
}

/// Sidebar title from the first prompt: one line, at most 44 chars.
pub fn title_from_prompt(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if line.is_empty() {
        return UNTITLED.to_string();
    }
    let mut chars = line.chars();
    let mut title: String = chars.by_ref().take(44).collect();
    if chars.next().is_some() {
        title = title.trim_end().to_string();
        title.push('…');
    }
    title
}

/// Flatten the message log into the blocks the feed renders. Tool results are
/// paired with the call that produced them by `call_id` (the stored content is
/// the same `exit_code: …\n---\n<output>` text the model saw).
pub fn history_blocks(session: &AgentSession) -> Vec<HistoryBlock> {
    let mut out: Vec<HistoryBlock> = Vec::new();
    let mut pending: HashMap<String, usize> = HashMap::new();

    for m in &session.messages {
        match m {
            Message::System { .. } => {}
            Message::User { content } => out.push(HistoryBlock::User { text: content.clone() }),
            Message::Assistant { content, tool_calls } => {
                if let Some(text) = content.as_deref().filter(|t| !t.trim().is_empty()) {
                    out.push(HistoryBlock::Assistant { text: text.to_string() });
                }
                for call in tool_calls {
                    out.push(HistoryBlock::Tool {
                        call_id: call.id.clone(),
                        name: call.name.clone(),
                        args: display_args(&call.name, &call.arguments),
                        output: String::new(),
                        ok: false,
                        exit_code: None,
                        duration_ms: 0,
                    });
                    pending.insert(call.id.clone(), out.len() - 1);
                }
            }
            Message::Tool { call_id, name, content } => {
                let (ok, exit_code, duration_ms, output) = parse_tool_content(content);
                match pending.remove(call_id) {
                    Some(ix) => {
                        if let HistoryBlock::Tool { output: o, ok: k, exit_code: c, duration_ms: d, .. } =
                            &mut out[ix]
                        {
                            *o = output;
                            *k = ok;
                            *c = exit_code;
                            *d = duration_ms;
                        }
                    }
                    // Orphan result (blocked / unknown tool): still show it.
                    None => out.push(HistoryBlock::Tool {
                        call_id: call_id.clone(),
                        name: name.clone(),
                        args: String::new(),
                        output,
                        ok,
                        exit_code,
                        duration_ms,
                    }),
                }
            }
        }
    }
    out
}

/// Header line of a tool card: the command for `run_terminal`, compact JSON
/// for everything else (≤160 chars, like the live card).
pub fn display_args(name: &str, arguments: &str) -> String {
    if name == "run_terminal" {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(arguments) {
            if let Some(cmd) = v.get("command").and_then(|c| c.as_str()) {
                return cmd.to_string();
            }
        }
    }
    let s = arguments.trim();
    if s.chars().count() > 160 {
        format!("{}…", s.chars().take(160).collect::<String>())
    } else {
        s.to_string()
    }
}

/// Decode `render_tool_result` (`exit_code: N\nduration_ms: M\n---\n<out>`).
/// Anything else (denied, blocked, invalid arguments) is an error with the
/// text as its output.
fn parse_tool_content(content: &str) -> (bool, Option<i32>, u64, String) {
    let Some((head, body)) = content.split_once("\n---\n") else {
        return (false, None, 0, content.to_string());
    };
    let mut ok = true;
    let mut exit_code = None;
    let mut duration_ms = 0;
    for line in head.lines() {
        if let Some(v) = line.strip_prefix("exit_code: ") {
            exit_code = v.trim().parse::<i32>().ok();
            ok = exit_code == Some(0);
        }
        if let Some(v) = line.strip_prefix("duration_ms: ") {
            duration_ms = v.trim().parse().unwrap_or(0);
        }
    }
    (ok, exit_code, duration_ms, body.to_string())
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
    use crate::agent::ToolResult;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kerang-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn sample_session() -> AgentSession {
        let mut s = AgentSession::new(UNTITLED, 32_768);
        s.id = SessionId("kerang-test0001".into());
        s.push_user("list the files");
        s.messages.push(Message::Assistant {
            content: Some("Let me look.".into()),
            tool_calls: vec![ToolCall {
                id: "c1".into(),
                name: "run_terminal".into(),
                arguments: r#"{"command":"ls -la"}"#.into(),
            }],
        });
        s.push_tool_result(&ToolResult {
            call_id: "c1".into(),
            name: "run_terminal".into(),
            ok: true,
            output: "a.txt\nb.txt".into(),
            duration_ms: 42,
        });
        s.messages.push(Message::Assistant {
            content: Some("Two files.".into()),
            tool_calls: vec![],
        });
        s.prompt_tokens = 1234;
        s
    }

    #[test]
    fn save_load_round_trips_tool_calls_and_usage() {
        let dir = tmp("roundtrip");
        let s = sample_session();
        save(&dir, &s).unwrap();
        let back = load(&dir, &s.id.0).unwrap();
        assert_eq!(back.title, s.title);
        assert_eq!(back.prompt_tokens, 1234);
        assert_eq!(back.messages.len(), 4);
        match &back.messages[1] {
            Message::Assistant { tool_calls, .. } => {
                assert_eq!(tool_calls[0].name, "run_terminal");
                assert_eq!(tool_calls[0].arguments, r#"{"command":"ls -la"}"#);
            }
            other => panic!("unexpected: {other:?}"),
        }
        match &back.messages[2] {
            Message::Tool { call_id, content, .. } => {
                assert_eq!(call_id, "c1");
                assert!(content.starts_with("exit_code: 0"));
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn list_is_newest_first_and_skips_junk() {
        let dir = tmp("list");
        let mut a = AgentSession::new("first", 32_768);
        a.id = SessionId("kerang-aaaa".into());
        save(&dir, &a).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let mut b = AgentSession::new("second", 32_768);
        b.id = SessionId("kerang-bbbb".into());
        save(&dir, &b).unwrap();
        std::fs::write(dir.join("notes.txt"), b"not json").unwrap();
        std::fs::write(dir.join("broken.json"), b"{ nope").unwrap();

        let l = list(&dir);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].id, "kerang-bbbb");
        assert_eq!(l[0].title, "second");
        assert_eq!(l[1].id, "kerang-aaaa");
    }

    #[test]
    fn load_missing_is_none() {
        let dir = tmp("missing");
        assert!(load(&dir, "kerang-nope").is_none());
    }

    #[test]
    fn title_from_first_prompt() {
        assert_eq!(title_from_prompt("  say hi in one word "), "say hi in one word");
        assert_eq!(title_from_prompt("\n\nfirst line\nsecond"), "first line");
        assert_eq!(title_from_prompt("   "), UNTITLED);
        let long = "x".repeat(80);
        let t = title_from_prompt(&long);
        assert_eq!(t.chars().count(), 45); // 44 + ellipsis
        assert!(t.ends_with('…'));
    }

    #[test]
    fn history_pairs_calls_with_results() {
        let s = sample_session();
        let h = history_blocks(&s);
        assert_eq!(h.len(), 4);
        assert_eq!(h[0], HistoryBlock::User { text: "list the files".into() });
        assert_eq!(h[1], HistoryBlock::Assistant { text: "Let me look.".into() });
        match &h[2] {
            HistoryBlock::Tool { name, args, output, ok, exit_code, duration_ms, .. } => {
                assert_eq!(name, "run_terminal");
                assert_eq!(args, "ls -la");
                assert_eq!(output, "a.txt\nb.txt");
                assert!(*ok);
                assert_eq!(*exit_code, Some(0));
                assert_eq!(*duration_ms, 42);
            }
            other => panic!("expected tool block, got {other:?}"),
        }
        assert_eq!(h[3], HistoryBlock::Assistant { text: "Two files.".into() });
    }

    #[test]
    fn failed_and_denied_tools_are_not_ok() {
        let mut s = AgentSession::new(UNTITLED, 32_768);
        s.messages.push(Message::Assistant {
            content: None,
            tool_calls: vec![
                ToolCall { id: "c1".into(), name: "run_terminal".into(), arguments: r#"{"command":"false"}"#.into() },
                ToolCall { id: "c2".into(), name: "run_terminal".into(), arguments: r#"{"command":"rm -rf /"}"#.into() },
            ],
        });
        s.push_tool_result(&ToolResult {
            call_id: "c1".into(),
            name: "run_terminal".into(),
            ok: false,
            output: "boom".into(),
            duration_ms: 7,
        });
        s.messages.push(Message::Tool {
            call_id: "c2".into(),
            name: "run_terminal".into(),
            content: "denied by the user; command was not run".into(),
        });
        let h = history_blocks(&s);
        match &h[0] {
            HistoryBlock::Tool { ok, output, exit_code, duration_ms, .. } => {
                assert!(!ok);
                assert_eq!(*exit_code, Some(1));
                assert_eq!(output, "boom");
                assert_eq!(*duration_ms, 7);
            }
            other => panic!("{other:?}"),
        }
        match &h[1] {
            HistoryBlock::Tool { ok, output, exit_code, .. } => {
                assert!(!ok);
                assert_eq!(*exit_code, None);
                assert!(output.contains("denied by the user"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn exa_args_fall_back_to_raw_json() {
        let args = r#"{"query":"exa mcp","numResults":3}"#;
        assert_eq!(display_args("web_search_exa", args), args);
        let huge = format!(r#"{{"query":"{}"}}"#, "x".repeat(300));
        let shown = display_args("web_search_exa", &huge);
        assert_eq!(shown.chars().count(), 161);
    }
}
