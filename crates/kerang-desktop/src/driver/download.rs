//! Download manager for the built-in model.
//!
//! Kerang's model is fixed (`kerang_core::model::builtin()`). This module makes
//! sure its gguf exists under `~/Library/Application Support/Kerang/models/`,
//! resumes an interrupted transfer, and **proves the file with sha256** before
//! `llama-server` is allowed to load it.
//!
//! [`ensure`] resolution order:
//!
//! 1. own copy, right size, stamp matches          → done (no hashing)
//! 2. own copy, right size, no stamp               → sha256 → stamp → done
//!    (mismatch → delete, fall through)
//! 3. dev copy in `~/models/` with the right size  → hard-link/copy → sha256 → done
//! 4. otherwise                                    → GET (Range resume) → `.part`
//!                                                    → sha256 → rename → stamp
//!
//! The stamp is `<file>.sha256` written only after a successful verify, so a
//! normal boot costs one `stat` instead of re-hashing 1.8 GB every launch.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use kerang_core::llama::server::model_file_ok;
use kerang_core::model::{self, BuiltinModel};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

/// Progress snapshot handed to the UI on every tick (see `HostEvent::Download`).
#[derive(Debug, Clone, Default)]
pub struct Progress {
    /// `checking` | `downloading` | `verifying` | `adopting` | `ready` | `error`
    pub state: String,
    pub received: u64,
    pub total: u64,
    pub speed_bps: u64,
    pub eta_secs: u64,
    pub detail: String,
}

impl Progress {
    fn new(state: &str, received: u64, total: u64, detail: &str) -> Self {
        Self {
            state: state.to_string(),
            received,
            total,
            speed_bps: 0,
            eta_secs: 0,
            detail: detail.to_string(),
        }
    }
}

/// `<file>.sha256` next to the gguf.
pub fn stamp_path(model_path: &Path) -> PathBuf {
    let name = model_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    model_path.with_file_name(format!("{name}.sha256"))
}

/// `<file>.part` — the in-flight download; renamed on success.
pub fn part_path(model_path: &Path) -> PathBuf {
    let name = model_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    model_path.with_file_name(format!("{name}.part"))
}

fn stamp_ok(stamp: &Path, m: &BuiltinModel) -> bool {
    std::fs::read_to_string(stamp)
        .map(|s| s.trim().eq_ignore_ascii_case(m.sha256))
        .unwrap_or(false)
}

fn write_stamp(stamp: &Path, m: &BuiltinModel) {
    let _ = std::fs::write(stamp, format!("{}\n", m.sha256));
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// Streaming sha256 over a file (1 MiB chunks). `on_bytes` receives the
/// running total so callers can render a verify progress bar.
pub fn sha256_file(path: &Path, mut on_bytes: impl FnMut(u64)) -> std::io::Result<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut done = 0u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        done += n as u64;
        on_bytes(done);
    }
    Ok(hex(&hasher.finalize()))
}

/// Hash `path` on a blocking thread while ticking progress into the UI.
/// Returns the hex digest.
async fn hash_with_progress(
    path: &Path,
    total: u64,
    detail: &str,
    tick: &mut impl FnMut(Progress),
) -> Result<String, String> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<u64>();
    let p = path.to_path_buf();
    let mut join = tokio::task::spawn_blocking(move || {
        sha256_file(&p, |done| {
            let _ = tx.send(done);
        })
    });
    let mut last = Instant::now() - Duration::from_millis(200);
    let detail = detail.to_string();
    let result = loop {
        tokio::select! {
            res = &mut join => break res,
            Some(done) = rx.recv() => {
                if last.elapsed() >= Duration::from_millis(150) {
                    last = Instant::now();
                    tick(Progress::new("verifying", done, total, &detail));
                }
            }
        }
    };
    let digest = result.map_err(|e| format!("hash task: {e}"))?.map_err(|e| format!("hash: {e}"))?;
    tick(Progress::new("verifying", total, total, &detail));
    Ok(digest)
}

/// Compare `path` against `m.sha256` (ticks `verifying` events).
async fn verify(
    path: &Path,
    m: &BuiltinModel,
    detail: &str,
    tick: &mut impl FnMut(Progress),
) -> Result<bool, String> {
    let digest = hash_with_progress(path, m.size_bytes, detail, tick).await?;
    Ok(digest.eq_ignore_ascii_case(m.sha256))
}

/// The dev copy in `~/models/` if it exists (never required, only a fast path
/// so a developer who already downloaded the gguf does not fetch 1.8 GB again).
fn dev_copy(m: &BuiltinModel) -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("models").join(m.file_name))
}

/// Hard-link (same volume, 0 bytes on disk) or fall back to a copy.
fn link_or_copy(src: &Path, dest: &Path) -> std::io::Result<()> {
    let _ = std::fs::remove_file(dest);
    if std::fs::hard_link(src, dest).is_ok() {
        return Ok(());
    }
    std::fs::copy(src, dest).map(|_| ())
}

/// GET `url` into `part`, resuming from its current length when the server
/// honours `Range` and restarting from zero when it does not.
pub async fn fetch(
    client: &reqwest::Client,
    url: &str,
    part: &Path,
    total: u64,
    cancel: &AtomicBool,
    tick: &mut impl FnMut(Progress),
) -> Result<(), String> {
    if let Some(parent) = part.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let existing = std::fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    if existing == total && total > 0 {
        return Ok(());
    }

    let mut req = client.get(url);
    if existing > 0 && existing < total {
        req = req.header(reqwest::header::RANGE, format!("bytes={existing}-"));
    }
    let resp = req.send().await.map_err(|e| format!("request failed: {e}"))?;
    let status = resp.status();

    let mut have;
    let mut file = if status == reqwest::StatusCode::PARTIAL_CONTENT && existing > 0 {
        have = existing;
        tokio::fs::OpenOptions::new()
            .append(true)
            .open(part)
            .await
            .map_err(|e| format!("open {}: {e}", part.display()))?
    } else if status.is_success() {
        have = 0;
        tokio::fs::File::create(part)
            .await
            .map_err(|e| format!("create {}: {e}", part.display()))?
    } else {
        return Err(format!("HTTP {} from {url}", status.as_u16()));
    };

    let started = Instant::now();
    let mut last_emit = Instant::now() - Duration::from_millis(200);
    let mut last_bytes = have;
    let mut last_time = started;
    let mut speed = 0u64;

    tick(Progress::new("downloading", have, total, &model::builtin().file_name));

    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        if cancel.load(Ordering::Relaxed) {
            let _ = file.flush().await;
            return Err("cancelled".into());
        }
        let chunk = chunk.map_err(|e| format!("stream error: {e}"))?;
        file.write_all(&chunk)
            .await
            .map_err(|e| format!("write {}: {e}", part.display()))?;
        have += chunk.len() as u64;

        let now = Instant::now();
        if now.duration_since(last_emit) >= Duration::from_millis(150) || have >= total {
            let dt = now.duration_since(last_time).as_secs_f64();
            if dt > 0.0 {
                speed = ((have - last_bytes) as f64 / dt) as u64;
                last_bytes = have;
                last_time = now;
            }
            last_emit = now;
            let eta = if speed > 0 && total > have {
                (total - have) / speed
            } else {
                0
            };
            tick(Progress {
                state: "downloading".into(),
                received: have,
                total,
                speed_bps: speed,
                eta_secs: eta,
                detail: model::builtin().file_name.to_string(),
            });
        }
    }
    file.flush()
        .await
        .map_err(|e| format!("flush {}: {e}", part.display()))?;
    drop(file);

    if total > 0 && have != total {
        return Err(format!("download incomplete: {have} / {total} bytes"));
    }
    Ok(())
}

/// Make sure the built-in model is installed, verified and ready to load.
/// Returns the absolute path of the verified gguf.
pub async fn ensure(
    client: &reqwest::Client,
    app_support: &Path,
    cancel: &AtomicBool,
    tick: &mut impl FnMut(Progress),
) -> Result<PathBuf, String> {
    let m = model::builtin();
    let dest = m.path(app_support);
    if let Some(parent) = dest.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let stamp = stamp_path(&dest);
    let part = part_path(&dest);

    tick(Progress::new("checking", 0, m.size_bytes, &m.file_name));

    // 1. own copy already verified in a previous run.
    if model_file_ok(&dest, &m) && stamp_ok(&stamp, &m) {
        tick(Progress::new("ready", m.size_bytes, m.size_bytes, &dest.display().to_string()));
        return Ok(dest);
    }

    // 2. own copy present but unverified (e.g. from an older build).
    if model_file_ok(&dest, &m) {
        let ok = verify(&dest, &m, "verifying existing file", tick).await?;
        if ok {
            write_stamp(&stamp, &m);
            tick(Progress::new("ready", m.size_bytes, m.size_bytes, &dest.display().to_string()));
            return Ok(dest);
        }
        tracing::warn!("existing model failed sha256 — deleting {}", dest.display());
        let _ = std::fs::remove_file(&dest);
        let _ = std::fs::remove_file(&stamp);
    }

    // 3. adopt a verified dev copy from ~/models (no network needed).
    if let Some(dev) = dev_copy(&m) {
        if model_file_ok(&dev, &m) {
            tick(Progress::new("adopting", 0, m.size_bytes, &format!("from {}", dev.display())));
            if link_or_copy(&dev, &dest).is_ok() {
                let ok = verify(&dest, &m, "verifying ~/models copy", tick).await?;
                if ok {
                    write_stamp(&stamp, &m);
                    tick(Progress::new("ready", m.size_bytes, m.size_bytes, &dest.display().to_string()));
                    return Ok(dest);
                }
            }
            let _ = std::fs::remove_file(&dest);
        }
    }

    // 4. download (resumes from `part` if a previous attempt was interrupted).
    if let Err(err) = fetch(client, m.download_url, &part, m.size_bytes, cancel, tick).await {
        return Err(err);
    }
    let ok = match verify(&part, &m, "verifying download", tick).await {
        Ok(ok) => ok,
        Err(err) => return Err(err),
    };
    if !ok {
        let _ = std::fs::remove_file(&part);
        return Err(format!(
            "sha256 mismatch — the downloaded file does not match {} and was deleted; retry the download",
            m.sha256
        ));
    }
    std::fs::rename(&part, &dest).map_err(|e| format!("rename into place: {e}"))?;
    write_stamp(&stamp, &m);
    tick(Progress::new("ready", m.size_bytes, m.size_bytes, &dest.display().to_string()));
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_the_known_vector() {
        let dir = std::env::temp_dir().join("kerang-dl-test-sha");
        let _ = std::fs::create_dir_all(&dir);
        let f = dir.join("abc.txt");
        std::fs::write(&f, b"abc").unwrap();
        let mut seen = 0u64;
        let got = sha256_file(&f, |n| seen = n).unwrap();
        assert_eq!(got, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(seen, 3);
        let _ = std::fs::remove_file(&f);
    }

    #[test]
    fn stamp_and_part_paths() {
        let p = Path::new("/tmp/models/Spark.gguf");
        assert_eq!(stamp_path(p), Path::new("/tmp/models/Spark.gguf.sha256"));
        assert_eq!(part_path(p), Path::new("/tmp/models/Spark.gguf.part"));
    }

    /// Tiny one-shot HTTP server: answers the first `n` connections with
    /// `respond(has_range)` so tests can exercise resume and restart.
    async fn serve(
        body: &'static [u8],
        honour_range: bool,
        n: usize,
    ) -> (String, tokio::task::JoinHandle<()>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            for _ in 0..n {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 2048];
                let k = sock.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..k]).to_string();
                let start = if honour_range {
                    req.lines()
                        .find_map(|l| {
                            let l = l.to_ascii_lowercase();
                            l.strip_prefix("range: bytes=")
                                .and_then(|v| v.trim().trim_end_matches('-').parse::<usize>().ok())
                        })
                        .unwrap_or(0)
                } else {
                    0
                };
                let slice = &body[start..];
                let head = if honour_range && start > 0 {
                    format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                        slice.len(),
                        start,
                        body.len() - 1,
                        body.len()
                    )
                } else {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        slice.len()
                    )
                };
                sock.write_all(head.as_bytes()).await.unwrap();
                sock.write_all(slice).await.unwrap();
                let _ = sock.shutdown().await;
            }
        });
        (format!("http://{addr}/model.gguf"), handle)
    }

    #[tokio::test]
    async fn fetch_resumes_from_partial_file() {
        static BODY: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz-the-quick-brown-fox";
        let dir = std::env::temp_dir().join("kerang-dl-test-resume");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("m.gguf.part");
        std::fs::write(&part, &BODY[..20]).unwrap();

        let (url, handle) = serve(BODY, true, 1).await;
        let cancel = AtomicBool::new(false);
        let mut states = Vec::new();
        fetch(&reqwest::Client::new(), &url, &part, BODY.len() as u64, &cancel, &mut |p| {
            states.push(p.state)
        })
        .await
        .unwrap();
        handle.await.unwrap();

        assert_eq!(std::fs::read(&part).unwrap(), BODY, "resume must not duplicate bytes");
        assert!(states.iter().any(|s| s == "downloading"));
    }

    #[tokio::test]
    async fn fetch_restarts_when_range_is_ignored() {
        static BODY: &[u8] = b"fresh-bytes-when-server-ignores-range";
        let dir = std::env::temp_dir().join("kerang-dl-test-restart");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("m.gguf.part");
        std::fs::write(&part, b"garbage-prefix").unwrap();

        let (url, handle) = serve(BODY, false, 1).await;
        let cancel = AtomicBool::new(false);
        fetch(&reqwest::Client::new(), &url, &part, BODY.len() as u64, &cancel, &mut |_| {})
            .await
            .unwrap();
        handle.await.unwrap();
        assert_eq!(std::fs::read(&part).unwrap(), BODY);
    }

    #[test]
    fn stamp_must_match_exactly() {
        let dir = std::env::temp_dir().join("kerang-dl-test-stamp");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let m = model::builtin();
        let stamp = dir.join("m.sha256");

        assert!(!stamp_ok(&stamp, &m), "missing stamp is not ok");
        write_stamp(&stamp, &m);
        assert!(stamp_ok(&stamp, &m), "written stamp is ok (trailing newline ignored)");

        std::fs::write(&stamp, "deadbeef\n").unwrap();
        assert!(!stamp_ok(&stamp, &m), "wrong digest is not ok");

        // A partial download must never pass `model_file_ok`, so `ensure`
        // cannot mistake it for an installed model.
        let partial = dir.join(m.file_name);
        std::fs::write(&partial, b"partial").unwrap();
        assert!(!model_file_ok(&partial, &m));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
