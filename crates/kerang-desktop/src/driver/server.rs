//! Owns the `llama-server` child process for the built-in model.
//!
//! Started once when the app boots (see `driver::worker`), health-polled until
//! `/health` returns 200, and killed on drop (`kill_on_drop`) or via [`stop`].
//! The argv comes from `kerang_core::llama::ServerArgs`; nothing here decides
//! flags.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use kerang_core::llama::server::{self, ServerArgs, ServerConfig};
use kerang_core::model;

/// Find a usable `llama-server` binary: `$KERANG_LLAMA_SERVER`, then the copy
/// bundled inside `Kerang.app/Contents/Resources/llama/bin/`, then the usual
/// Homebrew locations, then bare `llama-server` (PATH lookup by the OS).
pub fn resolve_binary() -> String {
    if let Ok(v) = std::env::var("KERANG_LLAMA_SERVER") {
        if !v.trim().is_empty() {
            return v;
        }
    }
    if let Some(bundled) = bundled_binary() {
        return bundled;
    }
    for candidate in [
        "/opt/homebrew/bin/llama-server",
        "/usr/local/bin/llama-server",
    ] {
        if Path::new(candidate).exists() {
            return candidate.to_string();
        }
    }
    "llama-server".to_string()
}

/// `<App>.app/Contents/Resources/llama/bin/llama-server`, derived from the
/// running executable at `Contents/MacOS/kerang`.
fn bundled_binary() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let path = if cfg!(windows) {
        exe.parent()?.join("llama/llama-server.exe")
    } else {
        exe.parent()?.parent()?.join("Resources/llama/bin/llama-server")
    };
    path.exists().then(|| path.to_string_lossy().into_owned())
}

/// Find the built-in gguf: first the app's own copy under
/// `~/Library/Application Support/Kerang/models/`, then the dev copy in
/// `~/models/`. The file size must match exactly (`server::model_file_ok`).
pub fn resolve_model_path(app_support: &Path) -> Option<PathBuf> {
    let m = model::builtin();
    let own = m.path(app_support);
    if server::model_file_ok(&own, &m) {
        return Some(own);
    }
    let home = std::env::home_dir()?;
    let dev = home.join("models").join(m.file_name);
    if server::model_file_ok(&dev, &m) {
        return Some(dev);
    }
    None
}

/// Grab a free loopback port by binding :0 and releasing it.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .unwrap_or(8080)
}

pub struct ModelServer {
    child: tokio::process::Child,
    pub config: ServerConfig,
}

impl ModelServer {
    /// Spawn `llama-server` for the built-in model and wait until `/health`
    /// reports ok. `log` is the file that receives the server's stdout/stderr.
    pub async fn start(app_support: &Path, log: &Path) -> Result<Self, String> {
        let model_path = resolve_model_path(app_support).ok_or_else(|| {
            format!(
                "model file not found: expected {} bytes at {} (or ~/models/{})",
                model::builtin().size_bytes,
                model::builtin().path(app_support).display(),
                model::builtin().file_name
            )
        })?;

        let binary = resolve_binary();
        let mut cfg = ServerConfig::new(binary, model_path, free_port());
        cfg.reasoning_budget = 512;
        let args = ServerArgs::build(&cfg, &model::builtin());

        if let Some(parent) = log.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let log_file = std::fs::File::create(log).map_err(|e| format!("log file: {e}"))?;
        let log_err = log_file.try_clone().map_err(|e| format!("log file: {e}"))?;

        tracing::info!("starting model server: {}", args.display());
        let mut command = tokio::process::Command::new(&args.program);
        #[cfg(windows)]
        command.creation_flags(super::CREATE_NO_WINDOW);
        let child = command
            .args(&args.args)
            .stdin(Stdio::null())
            .stdout(Stdio::from(log_file))
            .stderr(Stdio::from(log_err))
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("cannot spawn {}: {e}", args.program))?;

        let mut server = ModelServer {
            child,
            config: cfg,
        };
        server.wait_healthy().await?;
        Ok(server)
    }

    async fn wait_healthy(&mut self) -> Result<(), String> {
        let client = reqwest::Client::new();
        let url = format!("{}/health", self.config.base_url());
        for _ in 0..360 {
            if let Ok(Some(status)) = self.child.try_wait() {
                return Err(format!("llama-server exited early ({status})"));
            }
            if let Ok(resp) = client.get(&url).send().await {
                if resp.status().is_success() {
                    tracing::info!("model server ready on {}", self.config.base_url());
                    return Ok(());
                }
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        Err("llama-server did not become healthy within 90s".into())
    }

    pub fn base_url(&self) -> String {
        self.config.base_url()
    }

    /// Ask the child to exit (best effort).
    pub fn stop(&mut self) {
        let _ = self.child.start_kill();
    }
}
