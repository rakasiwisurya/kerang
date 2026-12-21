//! The agent worker: an actor on the tokio runtime that owns the model server,
//! the session, and the turn loop. It talks to the UI only through
//! [`HostEvent`]s sent over the tao event loop proxy.
//!
//! ```text
//! main (tao loop) ──Command──▶ worker ──spawn──▶ run_turn
//!        ▲                                          │
//!        └──────────── UserEvent::Host(HostEvent) ◀─┘
//! ```
//!
//! `run_turn` is a direct transcription of the loop described in
//! `kerang_core::agent`: stream → tool_calls → guardrails → approval gate →
//! execute → feed result back → repeat until the model answers with text or a
//! guardrail stops it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use kerang_core::agent::prompt::system_prompt;
use kerang_core::agent::{store, AgentSession, Guardrails, Limits, Message, SessionId, ToolResult, UNTITLED};
use kerang_core::hyperparams::{HyperParameters, Thinking};
use kerang_core::model;
use kerang_core::tools::run_terminal::{self, RunTerminalArgs};
use kerang_core::tools::{self, approval::{ApprovalDecision, ApprovalPolicy}};
use serde_json::Value;
use tao::event_loop::EventLoopProxy;
use tokio::sync::{mpsc, oneshot, watch, Mutex};

use crate::driver::download;
use crate::driver::exa::ExaClient;
use crate::driver::llama::{stream_chat, TurnSink};
use crate::driver::server::ModelServer;
use crate::driver::terminal;
use crate::ipc::{HostEvent, UserEvent};

/// Commands main sends to the worker.
#[derive(Debug)]
pub enum Command {
    Prompt { text: String },
    /// User pressed Stop: cancel the running turn.
    Stop,
    Approval { call_id: String, approved: bool },
    SetHyperParams(Box<HyperParameters>),
    NewSession,
    SwitchSession { id: String },
    Shutdown,
}

/// Handle kept by `main.rs`.
#[derive(Clone)]
pub struct DriverHandle {
    tx: mpsc::UnboundedSender<Command>,
}

impl DriverHandle {
    pub fn send(&self, cmd: Command) {
        let _ = self.tx.send(cmd);
    }
}

struct Ctx {
    proxy: EventLoopProxy<UserEvent>,
    workspace: PathBuf,
    hyper: Mutex<HyperParameters>,
    pending: Mutex<HashMap<String, oneshot::Sender<bool>>>,
    session: Mutex<AgentSession>,
    /// `~/Library/Application Support/Kerang/sessions` — one JSON per conversation.
    sessions_dir: PathBuf,
    http: reqwest::Client,
    exa: ExaClient,
    policy: ApprovalPolicy,
    busy: AtomicBool,
    /// Sender for the running turn's stop signal (`None` when idle).
    stop: Mutex<Option<watch::Sender<bool>>>,
    /// Set when the model manager or llama-server failed at boot, so a waiting
    /// prompt gives up instead of blocking for the full 15 min.
    boot_failed: AtomicBool,
    call_seq: AtomicU64,
    session_seq: AtomicU64,
}

fn emit(proxy: &EventLoopProxy<UserEvent>, ev: HostEvent) {
    let _ = proxy.send_event(UserEvent::Host(ev));
}

/// Spawn the worker on `runtime`; returns the handle and an ack channel for
/// graceful shutdown.
pub fn spawn(
    runtime: &tokio::runtime::Handle,
    proxy: EventLoopProxy<UserEvent>,
    workspace: PathBuf,
    app_support: PathBuf,
    initial_session: AgentSession,
) -> DriverHandle {
    let (tx, mut rx) = mpsc::unbounded_channel::<Command>();
    let sessions_dir = app_support.join("sessions");

    let ctx = Arc::new(Ctx {
        proxy: proxy.clone(),
        workspace,
        hyper: Mutex::new(HyperParameters::default()),
        pending: Mutex::new(HashMap::new()),
        session: Mutex::new(initial_session),
        sessions_dir,
        http: reqwest::Client::new(),
        exa: ExaClient::new(),
        policy: ApprovalPolicy::default(),
        busy: AtomicBool::new(false),
        stop: Mutex::new(None),
        boot_failed: AtomicBool::new(false),
        call_seq: AtomicU64::new(1),
        session_seq: AtomicU64::new(1),
    });

    let server_slot: Arc<Mutex<Option<ModelServer>>> = Arc::new(Mutex::new(None));
    let server_ready: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

    // Boot: start llama-server, then announce readiness.
    {
        let ctx = ctx.clone();
        let slot = server_slot.clone();
        let ready = server_ready.clone();
        runtime.spawn(async move {
            emit(&ctx.proxy, HostEvent::Status {
                state: "starting".into(),
                detail: "starting local model server".to_string(),
            });
            // Model manager first: make sure the built-in gguf exists and is
            // sha256-verified (downloads / resumes / adopts ~/models copy).
            let cancel = Arc::new(AtomicBool::new(false));
            let mut last_dl = std::time::Instant::now() - std::time::Duration::from_millis(500);
            let mut on_progress = |pr: download::Progress| {
                let force = pr.state == "ready" || pr.state == "error" || pr.state == "checking";
                if !force && last_dl.elapsed() < std::time::Duration::from_millis(120) {
                    return;
                }
                last_dl = std::time::Instant::now();
                emit(&ctx.proxy, HostEvent::Download {
                    state: pr.state,
                    received: pr.received,
                    total: pr.total,
                    speed_bps: pr.speed_bps,
                    eta_secs: pr.eta_secs,
                    detail: pr.detail,
                });
            };
            if let Err(err) = download::ensure(&ctx.http, &app_support, &cancel, &mut on_progress).await {
                tracing::error!("model download failed: {err}");
                ctx.boot_failed.store(true, Ordering::SeqCst);
                emit(&ctx.proxy, HostEvent::Download {
                    state: "error".into(),
                    received: 0, total: model::builtin().size_bytes, speed_bps: 0, eta_secs: 0,
                    detail: err.clone(),
                });
                emit(&ctx.proxy, HostEvent::Status { state: "error".into(), detail: err.clone() });
                emit(&ctx.proxy, HostEvent::Toast { text: "Model failed to start".into(), kind: "error".into() });
                return;
            }

            let log = app_support.join("logs/llama-server.log");
            match ModelServer::start(&app_support, &log).await {
                Ok(srv) => {
                    let url = srv.base_url();
                    emit(&ctx.proxy, HostEvent::Status {
                        state: "ready".into(),
                        detail: url.clone(),
                    });
                    *slot.lock().await = Some(srv);
                    *ready.lock().await = Some(url);
                }
                Err(err) => {
                    tracing::error!("model server failed: {err}");
                    ctx.boot_failed.store(true, Ordering::SeqCst);
                    emit(&ctx.proxy, HostEvent::Status { state: "error".into(), detail: err.clone() });
                    emit(&ctx.proxy, HostEvent::Toast { text: "Model failed to start".into(), kind: "error".into() });
                }
            }
        });
    }

    let ctx_loop = ctx.clone();
    runtime.spawn(async move {
        while let Some(cmd) = rx.recv().await {
            match cmd {
                Command::Prompt { text } => {
                    // If the model server is still booting, wait for it instead
                    // of dropping the prompt (the first message often arrives
                    // before llama-server has loaded the 1.8 GB gguf).
                    let mut base_url = server_ready.lock().await.clone();
                    if base_url.is_none() {
                        // A first run downloads 1.8 GB before the server can
                        // start, so this wait has to cover the whole download
                        // (15 min), not just gguf load time.
                        emit(&ctx_loop.proxy, HostEvent::Toast {
                            text: "Model is preparing…".into(),
                            kind: "info".into(),
                        });
                        for _ in 0..3600 {
                            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                            base_url = server_ready.lock().await.clone();
                            if base_url.is_some() {
                                break;
                            }
                            if ctx_loop.boot_failed.load(Ordering::SeqCst) {
                                break;
                            }
                        }
                    }
                    let Some(base_url) = base_url else {
                        emit(&ctx_loop.proxy, HostEvent::Toast {
                            text: if ctx_loop.boot_failed.load(Ordering::SeqCst) {
                                "Model failed to start".into()
                            } else {
                                "Model is still preparing — try again in a moment".into()
                            },
                            kind: "error".into(),
                        });
                        continue;
                    };
                    if ctx_loop.busy.swap(true, Ordering::SeqCst) {
                        emit(&ctx_loop.proxy, HostEvent::Toast {
                            text: "Still working on the previous request…".into(),
                            kind: "info".into(),
                        });
                        continue;
                    }
                    let ctx = ctx_loop.clone();
                    tokio::spawn(async move {
                        if let Err(err) = run_turn(&ctx, &base_url, text).await {
                            emit(&ctx.proxy, HostEvent::Error { message: err });
                        }
                        ctx.busy.store(false, Ordering::SeqCst);
                    });
                }
                Command::Stop => {
                    let tx = ctx_loop.stop.lock().await.clone();
                    match tx {
                        Some(tx) => {
                            let _ = tx.send(true);
                        }
                        None => emit(&ctx_loop.proxy, HostEvent::Toast {
                            text: "Nothing to stop".into(),
                            kind: "info".into(),
                        }),
                    }
                }
                Command::Approval { call_id, approved } => {
                    if let Some(tx) = ctx_loop.pending.lock().await.remove(&call_id) {
                        let _ = tx.send(approved);
                    }
                }
                Command::SetHyperParams(hp) => {
                    *ctx_loop.hyper.lock().await = hp.clamped();
                }
                Command::NewSession => {
                    if ctx_loop.busy.load(Ordering::SeqCst) {
                        emit(&ctx_loop.proxy, HostEvent::Toast {
                            text: "Cannot start a new session while a turn is running.".into(),
                            kind: "info".into(),
                        });
                        continue;
                    }
                    let seq = ctx_loop.session_seq.fetch_add(1, Ordering::SeqCst);
                    let mut sess = ctx_loop.session.lock().await;
                    save_quietly(&ctx_loop.sessions_dir, &sess);
                    let mut fresh = AgentSession::new(UNTITLED, model::builtin().context_tokens);
                    fresh.id = SessionId::generate(seq);
                    *sess = fresh;
                    emit_session_opened(&ctx_loop.proxy, &sess);
                    drop(sess);
                    let snap = sessions_snapshot(&ctx_loop.sessions_dir, &*ctx_loop.session.lock().await);
                    emit(&ctx_loop.proxy, HostEvent::Sessions { sessions: snap });
                }
                Command::SwitchSession { id } => {
                    if ctx_loop.busy.load(Ordering::SeqCst) {
                        emit(&ctx_loop.proxy, HostEvent::Toast {
                            text: "Cannot switch sessions while a turn is running.".into(),
                            kind: "info".into(),
                        });
                        continue;
                    }
                    let mut sess = ctx_loop.session.lock().await;
                    if sess.id.0 == id {
                        emit_session_opened(&ctx_loop.proxy, &sess);
                        continue;
                    }
                    save_quietly(&ctx_loop.sessions_dir, &sess);
                    match store::load(&ctx_loop.sessions_dir, &id) {
                        Some(loaded) => {
                            *sess = loaded;
                            emit_session_opened(&ctx_loop.proxy, &sess);
                        }
                        None => emit(&ctx_loop.proxy, HostEvent::Toast {
                            text: "Session not found".into(),
                            kind: "error".into(),
                        }),
                    }
                    drop(sess);
                    let snap = sessions_snapshot(&ctx_loop.sessions_dir, &*ctx_loop.session.lock().await);
                    emit(&ctx_loop.proxy, HostEvent::Sessions { sessions: snap });
                }
                Command::Shutdown => {
                    if let Some(mut srv) = server_slot.lock().await.take() {
                        srv.stop();
                    }
                    break;
                }
            }
        }
    });

    DriverHandle { tx }
}

async fn run_turn(ctx: &Arc<Ctx>, base_url: &str, text: String) -> Result<(), String> {
    let (stop_tx, mut stop_rx) = watch::channel(false);
    *ctx.stop.lock().await = Some(stop_tx);
    let mut sess = { ctx.session.lock().await.clone() };
    let result = run_turn_inner(ctx, base_url, text, &mut sess, &mut stop_rx).await;
    *ctx.stop.lock().await = None;
    // Always persist whatever the turn produced, even on error.
    save_quietly(&ctx.sessions_dir, &sess);
    *ctx.session.lock().await = sess;
    let snap = sessions_snapshot(&ctx.sessions_dir, &*ctx.session.lock().await);
    emit(&ctx.proxy, HostEvent::Sessions { sessions: snap });
    result
}

/// Sidebar list: everything on disk, plus the live session if its file is not
/// there yet (a fresh session that has no messages is not saved).
fn sessions_snapshot(dir: &std::path::Path, live: &AgentSession) -> Vec<kerang_core::agent::store::SessionSummary> {
    let mut list = store::list(dir);
    if !list.iter().any(|s| s.id == live.id.0) {
        list.insert(0, kerang_core::agent::store::SessionSummary {
            id: live.id.0.clone(),
            title: live.title.clone(),
            updated_ms: now_ms(),
            messages: live.messages.len() as u32,
        });
    }
    list
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn save_quietly(dir: &std::path::Path, sess: &AgentSession) {
    if sess.messages.is_empty() {
        return; // an untouched session is not worth a file yet
    }
    if let Err(err) = store::save(dir, sess) {
        tracing::warn!("save session failed: {err}");
    }
}

fn emit_session_opened(proxy: &EventLoopProxy<UserEvent>, sess: &AgentSession) {
    emit(proxy, HostEvent::SessionOpened {
        session_id: sess.id.0.clone(),
        title: sess.title.clone(),
        history: store::history_blocks(sess),
        prompt_tokens: sess.prompt_tokens,
        context_tokens: sess.context_tokens,
    });
}

async fn run_turn_inner(
    ctx: &Arc<Ctx>,
    base_url: &str,
    text: String,
    sess: &mut AgentSession,
    stop: &mut watch::Receiver<bool>,
) -> Result<(), String> {
    let started = Instant::now();
    if sess.title == UNTITLED {
        sess.title = store::title_from_prompt(&text);
    }
    sess.push_user(text);

    let mut guard = Guardrails::new(Limits::default());
    let mut force_no_think = false;
    let mut turn: u32 = 0;
    let finish: String;
    let mut last = LastUsage::default();

    'turns: loop {
        if *stop.borrow() {
            finish = "stopped".into();
            break;
        }
        turn += 1;
        emit(&ctx.proxy, HostEvent::TurnStarted { turn });

        if let kerang_core::agent::TurnVerdict::Finish(reason) = guard.begin_turn() {
            finish = "guardrail".into();
            emit(&ctx.proxy, HostEvent::Notice { text: reason });
            break;
        }

        let mut hp = ctx.hyper.lock().await.clone();
        if force_no_think {
            hp.thinking = Thinking::Off;
        }

        // system prompt + history
        let mut messages: Vec<Message> = Vec::with_capacity(sess.messages.len() + 1);
        messages.push(Message::System {
            content: system_prompt(&ctx.workspace.display().to_string()),
        });
        messages.extend(sess.messages.iter().cloned());

        let mut delta_buf = String::new();
        let tool_defs = tools::openai_tools();
        let mut on_delta = |chunk: &str| {
            delta_buf.push_str(chunk);
            emit(&ctx.proxy, HostEvent::Delta { text: chunk.to_string() });
        };
        let mut on_reasoning = |tokens: u32| {
            emit(&ctx.proxy, HostEvent::Reasoning { tokens });
        };

        let outcome = stream_chat(
            &ctx.http,
            base_url,
            &messages,
            &tool_defs,
            &hp,
            TurnSink {
                on_delta: &mut on_delta,
                on_reasoning: &mut on_reasoning,
            },
            stop,
        )
        .await?;

        last = LastUsage {
            prompt_tokens: outcome.prompt_tokens,
            cached_tokens: outcome.cached_tokens,
        };

        let assistant_text = if outcome.text.trim().is_empty() {
            None
        } else {
            Some(outcome.text.clone())
        };

        if outcome.stopped {
            if let Some(text) = assistant_text {
                sess.messages.push(Message::Assistant { content: Some(text), tool_calls: Vec::new() });
            }
            finish = "stopped".into();
            break;
        }

        sess.messages.push(Message::Assistant {
            content: assistant_text.clone(),
            tool_calls: outcome.tool_calls.clone(),
        });

        if outcome.tool_calls.is_empty() {
            if assistant_text.is_some() {
                guard.record_assistant_text();
                finish = outcome.finish_reason.clone();
                break;
            }
            // Empty answer — the model card warns this happens on tiny models
            // when thinking eats the whole budget. Retry once with thinking off.
            if outcome.finish_reason == "length" && guard.truncation_retries < 2 {
                guard.truncation_retries += 1;
                force_no_think = true;
                emit(&ctx.proxy, HostEvent::Notice {
                    text: "Model hit max_tokens before answering — retrying with thinking off.".into(),
                });
                // drop the empty assistant message we just pushed
                sess.messages.pop();
                continue;
            }
            finish = "empty".into();
            emit(&ctx.proxy, HostEvent::Notice {
                text: format!(
                    "Model returned an empty answer (finish: {}).",
                    if outcome.finish_reason.is_empty() { "stop" } else { &outcome.finish_reason }
                ),
            });
            break;
        }

        for (i, call) in outcome.tool_calls.iter().enumerate() {
            let call_id = if call.id.is_empty() {
                format!("call_{}_{}", turn, i as u64 + ctx.call_seq.fetch_add(1, Ordering::Relaxed))
            } else {
                call.id.clone()
            };

            // --- guardrail: duplicate / loop protection ---
            if let kerang_core::agent::TurnVerdict::Blocked(msg) =
                guard.check_call(&call.name, &call.arguments)
            {
                emit(&ctx.proxy, HostEvent::Notice { text: msg.clone() });
                sess.messages.push(Message::Tool {
                    call_id: call_id.clone(),
                    name: call.name.clone(),
                    content: format!("blocked by guardrail: {msg}"),
                });
                continue;
            }

            match call.name.as_str() {
                tools::RUN_TERMINAL => {
                    let args: Option<RunTerminalArgs> = serde_json::from_str(&call.arguments).ok();
                    let Some(args) = args else {
                        push_failed(sess, &call_id, &call.name, "invalid arguments (expected {\"command\": \"…\"})");
                        emit(&ctx.proxy, HostEvent::ToolDone {
                            call_id,
                            ok: false,
                            exit_code: None,
                            duration_ms: 0,
                            note: Some("invalid arguments".into()),
                        });
                        continue;
                    };

                    // --- approval gate for writing commands ---
                    let auto_approve = std::env::var("KERANG_AUTOAPPROVE").is_ok_and(|v| v == "1");
                    if !auto_approve && ctx.policy.classify(&args.command) == ApprovalDecision::Ask {
                        let (tx, mut rx) = oneshot::channel();
                        ctx.pending.lock().await.insert(call_id.clone(), tx);
                        emit(&ctx.proxy, HostEvent::ApprovalRequested {
                            call_id: call_id.clone(),
                            command: args.command.clone(),
                            hint: approval_hint(&args.command),
                        });
                        let mut stopped_at_gate = false;
                        let approved = tokio::select! {
                            biased;
                            _ = stop.changed() => { stopped_at_gate = true; false }
                            r = &mut rx => r.unwrap_or(false),
                        };
                        ctx.pending.lock().await.remove(&call_id);
                        emit(&ctx.proxy, HostEvent::ApprovalResolved { call_id: call_id.clone(), approved });
                        if stopped_at_gate {
                            sess.messages.push(Message::Tool {
                                call_id: call_id.clone(),
                                name: call.name.clone(),
                                content: "denied by the user; command was not run".into(),
                            });
                            finish = "stopped".into();
                            break 'turns;
                        }
                        if !approved {
                            sess.messages.push(Message::Tool {
                                call_id: call_id.clone(),
                                name: call.name.clone(),
                                content: "denied by the user; command was not run".into(),
                            });
                            guard.record_result(false, false);
                            continue;
                        }
                    }

                    emit(&ctx.proxy, HostEvent::ToolStarted {
                        call_id: call_id.clone(),
                        name: call.name.clone(),
                        args: args.command.clone(),
                    });

                    let proxy = ctx.proxy.clone();
                    let cid = call_id.clone();
                    let mut on_line = |line: &str| {
                        emit(&proxy, HostEvent::ToolOutput { call_id: cid.clone(), text: format!("{line}\n") });
                    };
                    let res = terminal::run(
                        ctx.workspace.clone(),
                        args.command.clone(),
                        args.timeout_or_default(),
                        &mut on_line,
                        stop,
                    )
                    .await;

                    emit(&ctx.proxy, HostEvent::ToolDone {
                        call_id: call_id.clone(),
                        ok: res.ok,
                        exit_code: res.exit_code,
                        duration_ms: res.duration_ms,
                        note: res.note.clone(),
                    });

                    let result = ToolResult {
                        call_id: call_id.clone(),
                        name: call.name.clone(),
                        ok: res.ok,
                        output: res.output.clone(),
                        duration_ms: res.duration_ms,
                    };
                    sess.push_tool_result(&result);
                    guard.record_result(res.ok, res.ok);
                    if res.stopped {
                        finish = "stopped".into();
                        break 'turns;
                    }
                }

                tools::WEB_SEARCH_EXA | tools::WEB_FETCH_EXA => {
                    let args: Value = serde_json::from_str(&call.arguments)
                        .unwrap_or_else(|_| Value::Object(Default::default()));
                    let arg_text = compact_args(&args);

                    emit(&ctx.proxy, HostEvent::ToolStarted {
                        call_id: call_id.clone(),
                        name: call.name.clone(),
                        args: arg_text.clone(),
                    });

                    let t0 = Instant::now();
                    let exa_result = tokio::select! {
                        biased;
                        _ = stop.changed() => Err("stopped by user".to_string()),
                        r = ctx.exa.call(&call.name, &args) => r,
                    };
                    if *stop.borrow() {
                        emit(&ctx.proxy, HostEvent::ToolDone {
                            call_id: call_id.clone(),
                            ok: false,
                            exit_code: None,
                            duration_ms: t0.elapsed().as_millis() as u64,
                            note: Some("stopped".into()),
                        });
                        sess.messages.push(Message::Tool {
                            call_id: call_id.clone(),
                            name: call.name.clone(),
                            content: "stopped by user".into(),
                        });
                        finish = "stopped".into();
                        break 'turns;
                    }
                    match exa_result {
                        Ok(text) => {
                            let text = run_terminal::truncate_tail(&text, run_terminal::MAX_OUTPUT_BYTES);
                            emit(&ctx.proxy, HostEvent::ToolOutput {
                                call_id: call_id.clone(),
                                text: text.clone(),
                            });
                            let ms = t0.elapsed().as_millis() as u64;
                            emit(&ctx.proxy, HostEvent::ToolDone {
                                call_id: call_id.clone(),
                                ok: true,
                                exit_code: None,
                                duration_ms: ms,
                                note: None,
                            });
                            let result = ToolResult {
                                call_id: call_id.clone(),
                                name: call.name.clone(),
                                ok: true,
                                output: text,
                                duration_ms: ms,
                            };
                            sess.push_tool_result(&result);
                            guard.record_result(true, true);
                        }
                        Err(err) => {
                            emit(&ctx.proxy, HostEvent::ToolOutput {
                                call_id: call_id.clone(),
                                text: format!("{err}\n"),
                            });
                            let ms = t0.elapsed().as_millis() as u64;
                            emit(&ctx.proxy, HostEvent::ToolDone {
                                call_id: call_id.clone(),
                                ok: false,
                                exit_code: None,
                                duration_ms: ms,
                                note: Some("request failed".into()),
                            });
                            let result = ToolResult {
                                call_id: call_id.clone(),
                                name: call.name.clone(),
                                ok: false,
                                output: err,
                                duration_ms: ms,
                            };
                            sess.push_tool_result(&result);
                            guard.record_result(false, false);
                        }
                    }
                }

                other => {
                    let msg = format!("unknown tool: {other}");
                    emit(&ctx.proxy, HostEvent::Notice { text: msg.clone() });
                    emit(&ctx.proxy, HostEvent::ToolDone {
                        call_id,
                        ok: false,
                        exit_code: None,
                        duration_ms: 0,
                        note: Some("unknown tool".into()),
                    });
                    sess.messages.push(Message::Tool {
                        call_id: call.id.clone(),
                        name: other.to_string(),
                        content: msg,
                    });
                }
            }
        }
    }

    let used = if last.prompt_tokens > 0 {
        last.prompt_tokens
    } else {
        sess.approx_tokens()
    };

    sess.prompt_tokens = used;
    emit(&ctx.proxy, HostEvent::TurnDone {
        used_tokens: used,
        context_tokens: sess.context_tokens,
        cached_tokens: last.cached_tokens,
        session_id: sess.id.0.clone(),
        finish: format!("{finish} · {:.1}s", started.elapsed().as_secs_f32()),
    });

    Ok(())
}

#[derive(Default)]
struct LastUsage {
    prompt_tokens: u32,
    cached_tokens: u32,
}

fn push_failed(sess: &mut AgentSession, call_id: &str, name: &str, msg: &str) {
    sess.messages.push(Message::Tool {
        call_id: call_id.to_string(),
        name: name.to_string(),
        content: msg.to_string(),
    });
}

/// One-line summary of the arguments for the tool card header.
fn compact_args(args: &Value) -> String {
    let s = serde_json::to_string(args).unwrap_or_default();
    if s.chars().count() > 160 {
        format!("{}…", s.chars().take(160).collect::<String>())
    } else {
        s
    }
}

/// Short label for the `em` in the approval card: what the command will touch.
fn approval_hint(cmd: &str) -> String {
    if let Some(idx) = cmd.find('>') {
        let rest = cmd[idx + 1..].trim_start_matches('>').trim();
        let target = rest.split_whitespace().next().unwrap_or("");
        if !target.is_empty() && !target.starts_with('&') {
            return format!("writes {}", target.trim_matches(|c| c == '\'' || c == '"'));
        }
    }
    if cmd.contains("cargo build") || cmd.contains("cargo test") {
        return "writes ./target".into();
    }
    if cmd.contains("git commit") || cmd.contains("git add") {
        return "changes git state".into();
    }
    if cmd.starts_with("rm ") || cmd.contains(" rm ") {
        return "deletes files".into();
    }
    "writes to disk".into()
}
