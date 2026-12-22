//! kerang-desktop — the macOS shell.
//!
//! Thin on purpose: window (tao) + transparent webview (wry) + the IPC bridge,
//! plus the tokio runtime that hosts [`driver::worker`].
//!
//! ```text
//! tao window (vibrancy) ── wry webview (kerang:// from ui/)
//!        ▲                        │ window.ipc.postMessage(ClientMsg)
//!        │ UserEvent              ▼
//!        └──────────── event loop ── evaluate window.kerang.receive(HostEvent)
//!                              ▲
//!                     driver::worker (tokio) ── llama-server · zsh · Exa MCP
//! ```

// Release builds on Windows open no console window next to the app.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod assets;
mod driver;
mod ipc;
mod window;

use std::path::PathBuf;

use driver::{worker, Command};
use ipc::{ClientMsg, HostEvent, UserEvent};
use kerang_core::agent::{store, AgentSession, SessionId, UNTITLED};
use kerang_core::model;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use wry::http::Request;
use wry::{WebView, WebViewBuilder};

/// `~/Library/Application Support/Kerang`, or `%APPDATA%\Kerang` on Windows.
fn app_support_dir() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("."));
    if cfg!(windows) {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData/Roaming"))
            .join("Kerang")
    } else {
        home.join("Library/Application Support/Kerang")
    }
}

fn main() -> wry::Result<()> {
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .init();

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("tokio runtime");

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = window::create(&event_loop);
    #[cfg(target_os = "macos")]
    window::nudge_traffic_lights(&window);

    // Finder launches an .app with cwd `/`; running commands there would be
    // useless (and often denied), so fall back to the home directory.
    let workspace = match std::env::current_dir() {
        Ok(dir) if dir != PathBuf::from("/") => dir,
        _ => std::env::home_dir()
            .unwrap_or_else(|| PathBuf::from(".")),
    };
    let app_support = app_support_dir();
    let _ = std::fs::create_dir_all(&app_support);

    // Restore the most recent conversation; otherwise start a fresh one.
    let sessions_dir = app_support.join("sessions");
    let initial_session = store::list(&sessions_dir)
        .first()
        .and_then(|s| store::load(&sessions_dir, &s.id))
        .unwrap_or_else(|| {
            let mut s = AgentSession::new(UNTITLED, model::builtin().context_tokens);
            s.id = SessionId::generate(0);
            s
        });
    let driver = worker::spawn(
        runtime.handle(),
        proxy.clone(),
        workspace.clone(),
        app_support,
        initial_session.clone(),
    );

    let ipc_proxy = proxy.clone();
    let webview = WebViewBuilder::new()
        .with_transparent(cfg!(target_os = "macos"))
        .with_custom_protocol("kerang".into(), move |_id, req| assets::serve(&req))
        .with_ipc_handler(move |req: Request<String>| match serde_json::from_str::<ClientMsg>(req.body()) {
            Ok(msg) => {
                tracing::info!(target: "ipc", "client: {msg:?}");
                let _ = ipc_proxy.send_event(UserEvent::Client(msg));
            }
            Err(err) => tracing::warn!("ignoring malformed ipc message: {err}"),
        })
        .with_url("kerang://localhost/index.html")
        .with_devtools(cfg!(debug_assertions))
        .build(&window)?;

    let webview = Some(webview);

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                driver.send(Command::Shutdown);
                *control_flow = ControlFlow::Exit;
            }

            Event::UserEvent(UserEvent::Host(ev)) => push(&webview, &ev),

            Event::UserEvent(UserEvent::Client(msg)) => match msg {
                ClientMsg::Ready => {
                    let mut sessions = store::list(&sessions_dir);
                    // A brand-new, still-empty session has no file yet but must
                    // still show up as the active row in the sidebar.
                    if !sessions.iter().any(|s| s.id == initial_session.id.0) {
                        sessions.insert(0, store::SessionSummary {
                            id: initial_session.id.0.clone(),
                            title: initial_session.title.clone(),
                            updated_ms: 0,
                            messages: initial_session.messages.len() as u32,
                        });
                    }
                    push(
                        &webview,
                        &HostEvent::boot(workspace.display().to_string(), &initial_session, sessions),
                    );
                }
                ClientMsg::DragWindow => {
                    if let Err(err) = window.drag_window() {
                        tracing::debug!("drag_window: {err}");
                    }
                }
                ClientMsg::Prompt { text } => driver.send(Command::Prompt { text }),
                ClientMsg::Stop => driver.send(Command::Stop),
                ClientMsg::Approval { call_id, approved } => {
                    driver.send(Command::Approval { call_id, approved })
                }
                ClientMsg::NewSession => driver.send(Command::NewSession),
                ClientMsg::SwitchSession { id } => driver.send(Command::SwitchSession { id }),
                ClientMsg::SetHyperParams { hyperparams } => {
                    driver.send(Command::SetHyperParams(Box::new(hyperparams)))
                }
            },
            _ => {}
        }
    });
}

/// Evaluate a [`HostEvent`] in the page (`window.kerang.receive`).
fn push(webview: &Option<WebView>, event: &HostEvent) {
    let Some(wv) = webview.as_ref() else { return };
    match serde_json::to_string(event) {
        Ok(json) => {
            // One line per event in the app log — also what the e2e check greps.
            tracing::info!(target: "host_event", "{}", json);
            if let Err(err) = wv.evaluate_script(&format!(
                "window.kerang && window.kerang.receive({json});"
            )) {
                tracing::warn!("evaluate_script failed: {err}");
            }
        }
        Err(err) => tracing::warn!("serialize host event: {err}"),
    }
}
