//! Executes `run_terminal` calls: `zsh -lc <command>` inside the workspace,
//! streaming stdout/stderr lines to the UI, with a timeout and real exit code.
//!
//! Output is capped to the tail (`run_terminal::MAX_OUTPUT_BYTES`) — a 1.7 B
//! model cannot read 200 KB of build logs.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

use kerang_core::tools::run_terminal;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant as TokioInstant;

/// Result of one command.
#[derive(Debug, Clone)]
pub struct ExecResult {
    pub ok: bool,
    pub exit_code: Option<i32>,
    pub output: String,
    pub duration_ms: u64,
    pub note: Option<String>,
    /// User hit Stop: the child was killed.
    pub stopped: bool,
}

#[cfg(not(windows))]
fn shell(command: &str) -> tokio::process::Command {
    let mut c = tokio::process::Command::new("/bin/zsh");
    c.arg("-lc").arg(command);
    c
}

/// Windows PowerShell: force UTF-8 output and pass the real exit code through.
#[cfg(windows)]
fn shell(command: &str) -> tokio::process::Command {
    let script = format!(
        "[Console]::OutputEncoding = [Text.Encoding]::UTF8\n{command}\n\
         if (-not $?) {{ if ($LASTEXITCODE) {{ exit $LASTEXITCODE }}; exit 1 }}"
    );
    let mut c = tokio::process::Command::new("powershell.exe");
    c.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", script.as_str()]);
    c.creation_flags(super::CREATE_NO_WINDOW);
    c
}

/// Kill the child. On Windows the whole tree must go, or grandchildren keep the
/// output pipes open and the reader tasks never finish.
async fn kill_tree(child: &mut tokio::process::Child) {
    #[cfg(windows)]
    if let Some(pid) = child.id() {
        let _ = tokio::process::Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .creation_flags(super::CREATE_NO_WINDOW)
            .output()
            .await;
    }
    let _ = child.kill().await;
}

/// Run `command` in `workspace`. Each output line is sent to `on_line`.
pub async fn run(
    workspace: PathBuf,
    command: String,
    timeout_s: u32,
    on_line: &mut (dyn FnMut(&str) + Send),
    stop: &watch::Receiver<bool>,
) -> ExecResult {
    let started = Instant::now();

    let mut child = match shell(&command)
        .current_dir(&workspace)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            return ExecResult {
                ok: false,
                exit_code: None,
                output: format!("spawn failed: {e}"),
                duration_ms: started.elapsed().as_millis() as u64,
                note: Some("spawn failed".into()),
                stopped: false,
            }
        }
    };

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (tx, mut rx) = mpsc::channel::<String>(256);

    let pump = |stream: Option<tokio::process::ChildStdout>, tx: mpsc::Sender<String>| async move {
        if let Some(s) = stream {
            let mut lines = BufReader::new(s).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if tx.send(line).await.is_err() {
                    break;
                }
            }
        }
    };
    let pump_err = |stream: Option<tokio::process::ChildStderr>, tx: mpsc::Sender<String>| async move {
        if let Some(s) = stream {
            let mut lines = BufReader::new(s).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if tx.send(line).await.is_err() {
                    break;
                }
            }
        }
    };

    let t1 = tokio::spawn(pump(stdout, tx.clone()));
    let t2 = tokio::spawn(pump_err(stderr, tx.clone()));
    drop(tx);

    let mut collected = String::new();
    let deadline = TokioInstant::now() + Duration::from_secs(timeout_s as u64);
    let mut stop = stop.clone();

    let mut timed_out = false;
    let mut stopped = false;
    // Drain lines until the reader tasks close the channel (child exited), the
    // timeout fires, or the user hits Stop.
    let status = loop {
        if *stop.borrow() {
            stopped = true;
            break std::process::ExitStatus::default();
        }
        tokio::select! {
            biased;
            _ = stop.changed() => {
                stopped = true;
                break std::process::ExitStatus::default();
            }
            _ = tokio::time::sleep_until(deadline) => {
                timed_out = true;
                break std::process::ExitStatus::default();
            }
            line = rx.recv() => match line {
                Some(line) => {
                    collected.push_str(&line);
                    collected.push('\n');
                    on_line(&line);
                }
                None => match child.wait().await {
                    Ok(st) => break st,
                    Err(e) => {
                        let _ = child.kill().await;
                        let _ = tokio::join!(t1, t2);
                        return ExecResult {
                            ok: false,
                            exit_code: None,
                            output: format!("wait failed: {e}"),
                            duration_ms: started.elapsed().as_millis() as u64,
                            note: Some("wait failed".into()),
                            stopped: false,
                        };
                    }
                },
            },
        }
    };
    if stopped || timed_out {
        // kill_on_drop would do it too, but kill+wait reaps the child now.
        kill_tree(&mut child).await;
        let _ = child.wait().await;
    }
    let _ = tokio::join!(t1, t2);

    let duration_ms = started.elapsed().as_millis() as u64;
    let output = run_terminal::truncate_tail(&collected.trim_end().to_string(), run_terminal::MAX_OUTPUT_BYTES);

    if stopped {
        return ExecResult {
            ok: false,
            exit_code: None,
            output: format!("{output}\n[stopped by user]"),
            duration_ms,
            note: Some("stopped".into()),
            stopped: true,
        };
    }
    if timed_out {
        return ExecResult {
            ok: false,
            exit_code: None,
            output: format!("{output}\n[timed out after {timeout_s}s]"),
            duration_ms,
            note: Some("timeout".into()),
            stopped: false,
        };
    }

    let code = status.code();
    ExecResult {
        ok: status.success(),
        exit_code: code,
        output,
        duration_ms,
        note: None,
        stopped: false,
    }
}
