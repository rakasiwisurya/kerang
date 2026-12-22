# Kerang — desktop app (Rust)

macOS shell + webview for the Kerang terminal agent. UI is the ported
`kerang-mockup/index.html` (v0.2); the built-in model is fixed:
**Spark-X2.6-1.7B Q8_0**.

```
app/
├── Cargo.toml                  # workspace (resolver 3, edition 2024)
├── ui/                         # the whole front-end, embedded into the binary
│   ├── index.html              # markup (1:1 with the mockup)
│   ├── app.css                 # styles (transparent bg — glass comes from macOS)
│   └── app.js                  # UI logic + window.kerang host bridge
└── crates/
    ├── kerang-core/            # pure domain logic — no UI, no OS deps, unit tested
    │   └── src/
    │       ├── model.rs        # THE model (fixed Q8_0) + paths + sha/size
    │       ├── hyperparams.rs  # sampling + thinking settings (inspector)
    │       ├── agent/          # message.rs · session.rs · guardrails.rs
    │       ├── tools/          # catalogue + approval policy
    │       │   ├── run_terminal.rs
    │       │   ├── exa.rs      # web_search_exa · web_fetch_exa (schemas)
    │       │   ├── approval.rs # read-only vs needs-approval policy
    │       │   └── schema.rs   # ToolSpec / ToolKind
    │       ├── llama/          # server.rs (argv) · request.rs (wire types)
    │       └── exa/            # MCP JSON-RPC + SSE parsing (transport-agnostic)
    └── kerang-desktop/         # the thin shell
        └── src/
            ├── main.rs        # event loop, wires webview ↔ IPC
            ├── window.rs      # tao window + NSVisualEffectView (vibrancy)
            ├── assets.rs      # kerang:// custom protocol over include_dir!(ui/)
            └── ipc.rs         # ClientMsg (JS→Rust) · HostEvent (Rust→JS)
```

## Layer rules

| Layer | May depend on | Must NOT |
|---|---|---|
| `kerang-core` | serde, thiserror, tracing | tao/wry/OS/IO-at-startup |
| `kerang-desktop` | `kerang-core`, tao, wry, window-vibrancy | contain business logic — the only `match` on messages is `main.rs` |
| `ui/` | browser APIs + `window.kerang`/`window.ipc` | own domain logic that belongs in core |

**Where to add X**

| Feature | Put it in |
|---|---|
| new tool (schema + approval rule) | `kerang-core/src/tools/<name>.rs`, register in `tools/mod.rs` |
| guardrail change | `kerang-core/src/agent/guardrails.rs` |
| new inspector field | `hyperparams.rs` **and** the matching `aria-label` input in `ui/index.html` |
| new HTTP/LLM/Exa logic | new module in `kerang-desktop/src/` (driver), keeping the wire types in core |
| new UI message kind | `kerang-desktop/src/ipc.rs` (`ClientMsg` or `HostEvent`) + one `match` arm in `main.rs` |
| new asset | drop it in `ui/` (served by `assets.rs`) |

## Run

```sh
cd app
cargo run            # debug window
cargo test           # kerang-core unit tests (33) + assets test
cargo clippy --workspace --all-targets
```

The model file is not downloaded yet by the app — it lives at
`~/models/Spark-X2.6-1.7B-Q8_0.gguf` on this machine; the app's own location is
`~/Library/Application Support/Kerang/models/Spark-X2.6-1.7B-Q8_0.gguf`
(`kerang_core::model::BuiltinModel::path`).

## Install (macOS)

```sh
cd app
scripts/make-app.sh                     # builds dist/Kerang.app + dist/Kerang-0.1.0-arm64.dmg
open dist/Kerang-0.1.0-arm64.dmg        # drag Kerang → Applications
```

`Kerang.app` is self-contained: the release binary (UI embedded), the icon, and
`llama-server` + its dylibs under `Contents/Resources/llama/` (Homebrew paths
rewritten to `@rpath`, ad-hoc signed — no Homebrew needed on the target Mac).
The model is **not** bundled: the app's download manager fetches
`Spark-X2.6-1.7B-Q8_0.gguf` (1.82 GB) into
`~/Library/Application Support/Kerang/models/` and sha256-verifies it on first
run. First launch of an ad-hoc-signed app: right-click → Open.
Needs `python3` + Pillow (icon) and `llama.cpp`, `ggml`, `openssl@4`, `libomp`
via Homebrew on the *build* machine only.

`scripts/make-app.sh` env overrides: `KERANG_LLAMA_SERVER_SRC` (default
`/opt/homebrew/bin/llama-server`).

## Current state

- [x] workspace + module layout above, 36 core unit tests + assets test
- [x] native window: transparent titlebar, full-size content view, vibrancy `UnderWindowBackground`
- [x] embedded UI served from `kerang://` (include_dir)
- [x] IPC bridge: `boot`, `status`, `turn_*`, `delta`, `reasoning`, `tool_*`, `approval_*`, `session_opened`, `sessions`, `toast`, `notice`, `error`
- [x] driver: spawns `llama-server` (argv from `llama::server::ServerArgs`), health poll, killed on exit
- [x] driver: streaming chat client, streamed `tool_calls` assembly
- [x] driver: `run_terminal` (`zsh -lc`, streamed lines, timeout, tail truncation) + approval gate
- [x] driver: Exa MCP transport (POST JSON-RPC → SSE), `web_search_exa` / `web_fetch_exa`, no bearer
- [x] agent loop: guardrails, approval, tool results, empty-answer retry with thinking off
- [x] UI renders live host events (markdown subset, token ring, session id)
- [x] model manager: download to App Support with progress, sha256 verify (`driver/download.rs`)
- [x] sessions: persisted per conversation, sidebar list + switch, restore on boot (`agent/store.rs`)
- [ ] terminal PTY view, diff view data
- [ ] `.app` bundle (Info.plist, icon, release build)

## Dev / test hooks

| env var | effect |
|---|---|
| `KERANG_LLAMA_SERVER` | override path to `llama-server` |
| `KERANG_AUTOPROMPT` | UI submits this text right after boot (e2e) |
| `KERANG_AUTOAPPROVE=1` | skip the approval gate (e2e only) |

`tracing` logs one line per host event (`target: host_event`) and per client
message (`target: ipc`), which is what the e2e check reads.

## End-to-end runs (verified)

| prompt | result |
|---|---|
| "List the files … with ls, then tell me how many there are." | 2 × `run_terminal` (`ls -la`, `find …`), exit 0, final markdown answer, 1163 tokens, 16.2 s |
| "Create a file named hello.txt containing …" | 1 × `run_terminal` (`printf … > hello.txt`), exit 0, file created |
| same, no auto-approve | `approval_requested` → `approval_resolved` → run → exit 0 |
| "Search the web for what Exa MCP is …" | 1 × `web_search_exa`, ok (526 ms), answer 4332 tokens |

## Model manager (`driver/download.rs`)

`ensure()` runs before `llama-server` is started (worker boot task) and picks
the first path that applies:

1. own copy + right size + `.sha256` stamp matches → done, no hashing, no network
2. own copy + right size, no stamp → stream-hash → stamp (mismatch → delete)
3. `~/models/<file>` with the right size → hard-link or copy → stream-hash → stamp
4. otherwise → GET with `Range` resume into `<file>.part` → stream-hash →
   rename → write `<file>.sha256`

Progress is pushed to the UI as `HostEvent::Download`
(`checking | adopting | downloading | verifying | ready | error`) → the bar
above the chat feed (`#dlBar`). Download stats (`received/total`, speed, ETA)
are computed in `fetch`; the hash runs on `spawn_blocking` with 1 MiB chunks so
the UI keeps ticking. A corrupt file is rejected (sha256 mismatch) and deleted.

## Sessions (sidebar)

The left drawer is sessions-only (the Workspace file tree was removed). One
JSON file per conversation in `~/Library/Application Support/Kerang/sessions/<id>.json`
(`kerang_core::agent::store`, atomic write via tmp + rename).

- a turn saves the session and pushes `HostEvent::Sessions`; the first prompt
  becomes the sidebar title (44 chars, one line)
- boot restores the newest session (`Boot { session_id, title, history: [HistoryBlock], prompt_tokens, context_tokens, sessions }`)
- clicking a row sends `{type:"switch_session", id}` → worker saves the live
  session, loads the file, replies `SessionOpened` with its `history`
- the search field filters the list client-side (title or id)
- tool cards in restored history are collapsed, with the same `exit N` chip and
  duration as the live card (`HistoryBlock::Tool { args, output, ok, exit_code, duration_ms }`)

## Windows

User guide, build steps and installer: [docs/WINDOWS.md](docs/WINDOWS.md).

Differences from macOS: native titlebar without vibrancy, `run_terminal` uses
Windows PowerShell (chained commands always ask for approval), data lives in
`%APPDATA%\Kerang`, and llama.cpp picks the GPU layer count itself.
