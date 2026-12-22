(() => {
  "use strict";
  const $  = (s, r = document) => r.querySelector(s);
  const $$ = (s, r = document) => [...r.querySelectorAll(s)];
  const sleep = ms => new Promise(r => setTimeout(r, ms));
  const root = document.documentElement;
  const feed = $("#feed");
  const input = $("#prompt");

  /* ---------- host bridge (Rust ⇄ webview) ----------
     Rust pushes HostEvents through window.kerang.receive(...);
     see crates/kerang-desktop/src/ipc for the protocol. */
  const hostListeners = new Set();
  window.kerang = {
    receive(evt) {
      hostListeners.forEach(fn => { try { fn(evt); } catch (err) { console.error(err); } });
    },
    on(fn) { hostListeners.add(fn); return () => hostListeners.delete(fn); },
    send(msg) { window.ipc?.postMessage(JSON.stringify(msg)); },
  };

  const scrollBottom = (smooth = true) =>
    feed.scrollTo({ top: feed.scrollHeight, behavior: smooth ? "smooth" : "auto" });

  /* ---------- delegated clicks in the feed ---------- */
  feed.addEventListener("click", e => {
    const head = e.target.closest(".tool-head");
    if (head) {
      const card = head.closest(".tool");
      const open = card.dataset.open === "true";
      card.dataset.open = String(!open);
      head.setAttribute("aria-expanded", String(!open));
      return;
    }
    const chip = e.target.closest(".suggest button");
    if (chip) {
      input.value = chip.dataset.fill || chip.textContent.trim();
      autosize();
      input.focus();
    }
  });

  /* ---------- views ---------- */
  function showView(name) {
    $$(".view").forEach(v => { v.hidden = v.id !== "view-" + name; });
    $$(".seg button").forEach(b => {
      const on = b.dataset.view === name;
      b.classList.toggle("active", on);
      b.setAttribute("aria-selected", String(on));
    });
  }
  $$(".seg button").forEach(b => b.addEventListener("click", () => showView(b.dataset.view)));

  /* ---------- composer ---------- */
  function autosize() {
    input.style.height = "auto";
    input.style.height = Math.min(input.scrollHeight, 140) + "px";
  }
  input.addEventListener("input", autosize);
  input.addEventListener("keydown", e => {
    if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); $("#composer").requestSubmit(); }
  });

  const esc = s => s.replace(/[&<>"]/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  const inline = s => esc(s)
    .replace(/`([^`]+)`/g, "<code>$1</code>")
    .replace(/\*\*([^*]+)\*\*/g, "<b>$1</b>");

  // Model output is markdown-ish. Render the subset a 1.7B model actually
  // emits — fenced code, headings, bullet/numbered lists, paragraphs, inline
  // code, **bold**, *italic* — instead of dumping raw fences and asterisks.
  const mdInline = s => esc(s)
    .replace(/`([^`]+)`/g, "<code>$1</code>")
    .replace(/\*\*([^*]+)\*\*/g, "<b>$1</b>")
    .replace(/(^|[\s(])\*([^*\n]+)\*/g, "$1<i>$2</i>");

  function md(text) {
    const src = String(text);
    // Odd number of fences = still streaming inside a code block: close it so
    // the tail renders as code instead of leaking raw backticks.
    const fences = (src.match(/```/g) || []).length;
    const parts = (fences % 2 ? src + "\n```" : src).split(/```[a-z0-9_+-]*\n?/i);

    const html = [];
    parts.forEach((part, i) => {
      if (i % 2 === 1) {
        html.push(`<pre class="md-code">${esc(part.replace(/\n$/, ""))}</pre>`);
        return;
      }
      // plain markdown: split into blocks by blank lines, one line = one block
      const lines = part.split("\n");
      let list = null; // "ul" | "ol"
      const closeList = () => { if (list) { html.push(`</${list}>`); list = null; } };
      for (const raw of lines) {
        const line = raw.replace(/\s+$/, "");
        if (!line.trim()) { closeList(); continue; }
        const h = line.match(/^\s{0,3}(#{1,6})\s+(.*)$/);
        if (h) { closeList(); html.push(`<div class="md-h">${mdInline(h[2])}</div>`); continue; }
        const ul = line.match(/^\s*[-*+]\s+(.*)$/);
        const ol = line.match(/^\s*\d+[.)]\s+(.*)$/);
        if (ul || ol) {
          const kind = ul ? "ul" : "ol";
          if (list !== kind) { closeList(); html.push(`<${kind}>`); list = kind; }
          html.push(`<li>${mdInline((ul || ol)[1])}</li>`);
          continue;
        }
        closeList();
        html.push(`<p>${mdInline(line)}</p>`);
      }
      closeList();
    });
    return html.join("");
  }

  function el(html) {
    const t = document.createElement("template");
    t.innerHTML = html.trim();
    return t.content.firstElementChild;
  }

  function appendUser(text) {
    feed.append(el(`<div class="msg user"><div class="bubble">${inline(text)}</div></div>`));
    scrollBottom();
  }

  const CHEV = `<svg class="chev" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg>`;
  const nearBottom = () => feed.scrollHeight - feed.scrollTop - feed.clientHeight < 120;

  function assistantShell() {
    const node = el(`<div class="assistant"><div class="col"></div></div>`);
    feed.append(node);
    return node.querySelector(".col");
  }

  async function typeInto(target, text, speed = 9) {
    target.classList.add("caret");
    let i = 0;
    while (i < text.length) {
      i = Math.min(text.length, i + (text.length > 80 ? 3 : 2));
      target.innerHTML = inline(text.slice(0, i));
      if (nearBottom()) feed.scrollTop = feed.scrollHeight;
      await sleep(speed);
    }
    target.classList.remove("caret");
    target.innerHTML = inline(text);
  }

  function toolCard(cmd, open = true, kind = "term", label = "run_terminal") {
    const glyph = kind === "mcp"
      ? `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"><circle cx="12" cy="12" r="7.6"/><path d="M4.6 12h14.8"/><path d="M12 4.4c2.2 2.3 3.1 4.9 3.1 7.6s-.9 5.3-3.1 7.6c-2.2-2.3-3.1-4.9-3.1-7.6s.9-5.3 3.1-7.6z"/></svg>`
      : `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m5.2 8.2 4 3.8-4 3.8"/><path d="M12.4 15.8h6.2"/></svg>`;
    return el(`
      <article class="tool" data-state="running" data-open="${open}" data-kind="${kind}">
        <button class="tool-head" aria-expanded="${open}">
          <span class="tool-glyph ${kind === "mcp" ? "exa" : ""}">${glyph}</span>
          <span class="tool-name">${esc(label)}</span>
          <code class="tool-cmd">${esc(cmd)}</code>
          <span class="tool-meta">
            <span class="chip live">running</span><span class="dur">…</span>${CHEV}
          </span>
        </button>
        <div class="tool-body"><div><pre class="term-out"></pre></div></div>
      </article>`);
  }

  /* ---------- host-driven conversation ----------
     Rust is the only source of truth: every model token, tool call, approval
     request and token count arrives as a HostEvent (see src/ipc.rs). */
  const conv = {
    busy: false,
    sessionId: "",
    col: null,        // current assistant column
    textEl: null,     // streaming .md element
    text: "",         // accumulated assistant text of the current message
    cards: new Map(), // call_id -> { card, out }
    gates: new Map(), // call_id -> approval element
  };

  function ensureCol() {
    if (!conv.col) {
      const col = assistantShell();
      col.append(el(`<div class="byline">Kerang <small>thinking…</small></div>`));
      conv.col = col;
    }
    return conv.col;
  }

  function setByline(text) {
    const b = conv.col?.querySelector(".byline small");
    if (b) b.textContent = text;
  }

  // One assistant message = several model turns (text → tool → text → …).
  // Each turn's text must start a NEW block so it lands BELOW the tool card
  // that preceded it; reusing the first text element would pile all text on
  // top and push every tool card to the bottom.
  function endText() {
    conv.textEl?.classList.remove("stream", "caret");
    conv.textEl = null;
    conv.text = "";
  }

  function finishMessage() {
    endText();
    conv.col = null;
  }

  const toastBox = $("#toasts");
  function toast(text, kind = "info") {
    if (!toastBox || !text) return;
    const t = document.createElement("div");
    t.className = `toast ${kind}`;
    const dot = document.createElement("span");
    dot.className = "t-dot";
    const label = document.createElement("span");
    label.textContent = text;
    t.append(dot, label);
    toastBox.append(t);
    const ttl = kind === "error" ? 5000 : 2800;
    setTimeout(() => { t.classList.add("out"); setTimeout(() => t.remove(), 220); }, ttl);
  }

  function note(text, cls = "note") {
    const col = ensureCol();
    const n = el(`<div class="md ${cls}"></div>`);
    n.textContent = text;
    col.append(n);
    if (nearBottom()) feed.scrollTop = feed.scrollHeight;
  }

  function fmtDur(ms) {
    return ms >= 1000 ? (ms / 1000).toFixed(1) + " s" : Math.round(ms) + " ms";
  }

  function fmtTokens(n) {
    return n >= 1000 ? (n / 1000).toFixed(1) + "k" : String(n);
  }

  const gateShieldWarn = `<span class="shield"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"><path d="M12 5.6v8.2"/><circle cx="12" cy="18" r="1.3" fill="currentColor" stroke="none"/></svg></span>`;
  const gateShieldOk = `<span class="shield"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><path d="m5.8 12.6 4 4 8.4-9"/></svg></span>`;
  const gateShieldNo = `<span class="shield"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"><path d="m7 7 10 10M17 7 7 17"/></svg></span>`;

  function onApprovalRequested(evt) {
    const col = ensureCol();
    const gate = el(`
      <div class="approval">
        <div class="ap-head">${gateShieldWarn} Needs your approval <small>${esc(evt.hint || "writes to disk")}</small></div>
        <div class="ap-cmd">${esc(evt.command)} <em>${esc(evt.hint || "")}</em></div>
        <div class="ap-actions">
          <button class="btn primary" data-approve="yes">Approve ⏎</button>
          <button class="btn" data-approve="no">Deny</button>
        </div>
      </div>`);
    gate.addEventListener("click", e => {
      const b = e.target.closest("[data-approve]");
      if (!b) return;
      gate.querySelectorAll("button").forEach(x => { x.disabled = true; });
      window.kerang.send({ type: "approval", call_id: evt.call_id, approved: b.dataset.approve === "yes" });
    });
    conv.gates.set(evt.call_id, gate);
    col.append(gate);
    scrollBottom();
  }

  function onApprovalResolved(evt) {
    const gate = conv.gates.get(evt.call_id);
    if (!gate) return;
    const cmd = gate.querySelector(".ap-cmd")?.textContent.trim() || "";
    gate.classList.add("approved");
    gate.innerHTML = evt.approved
      ? `<div class="ap-head">${gateShieldOk} Approved by you <small>just now</small></div>
         <div class="ap-cmd">${esc(cmd)} <em>approved</em></div>`
      : `<div class="ap-head">${gateShieldNo} Denied by you <small>just now</small></div>
         <div class="ap-cmd">${esc(cmd)} <em>skipped</em></div>`;
  }

  function onToolStarted(evt) {
    const col = ensureCol();
    const isExa = evt.name.startsWith("web_");
    const card = toolCard(evt.args, true, isExa ? "mcp" : "term", evt.name);
    const out = $(".term-out", card);
    conv.cards.set(evt.call_id, { card, out });
    col.append(card);
    scrollBottom();
  }

  function onToolOutput(evt) {
    const c = conv.cards.get(evt.call_id);
    if (!c) return;
    const lines = String(evt.text).replace(/\n$/, "").split("\n");
    for (const line of lines) {
      const ln = el(`<span class="ln"></span>`);
      ln.textContent = line;
      c.out.append(ln);
    }
    if (nearBottom()) feed.scrollTop = feed.scrollHeight;
  }

  function onToolDone(evt) {
    const c = conv.cards.get(evt.call_id);
    if (!c) return;
    const meta = $(".tool-meta", c.card);
    const chip = meta.querySelector(".chip");
    const dur = meta.querySelector(".dur");
    const ok = !!evt.ok;
    chip.className = ok ? "chip ok" : "chip err";
    chip.textContent = evt.exit_code != null ? "exit " + evt.exit_code : (ok ? "ok" : "error");
    dur.textContent = fmtDur(evt.duration_ms);
    c.card.dataset.state = ok ? "done" : "fail";
    if (evt.note) {
      const ln = el(`<span class="ln dim"></span>`);
      ln.textContent = "— " + evt.note;
      c.out.append(ln);
    }
  }

  function setBusy(on) {
    conv.busy = !!on;
    const send = $(".send"), stop = $("#stopBtn");
    if (send) send.hidden = conv.busy;
    if (stop) stop.hidden = !conv.busy;
  }

  function onTurnDone(evt) {
    setBusy(false);
    if (conv.col) {
      const b = conv.col.querySelector(".byline small");
      if (b) b.textContent = `${fmtTokens(evt.used_tokens)} tok · ${evt.finish || "done"}`;
    }
    finishMessage();
    setContext(evt.used_tokens, evt.context_tokens);
    const cached = $("#ctxCached");
    if (cached) cached.textContent = `${fmtTokens(evt.cached_tokens)} tok`;
    if (evt.session_id) setSession(evt.session_id);
  }

  /* ---------- model manager bar ---------- */
  const dlBar = $("#dlBar");
  const dlFill = $("#dlFill");
  const dlMeta = $("#dlMeta");

  function fmtBytes(n) {
    if (!n) return "0 B";
    const u = ["B", "KB", "MB", "GB"];
    let i = 0, v = n;
    while (v >= 1024 && i < u.length - 1) { v /= 1024; i++; }
    return (i >= 2 ? v.toFixed(2) : Math.round(v)) + " " + u[i];
  }
  function fmtEta(secs) {
    if (!secs) return "";
    const m = Math.floor(secs / 60), s = Math.round(secs % 60);
    return m ? `${m}m ${s}s left` : `${s}s left`;
  }

  function onDownload(evt) {
    if (!dlBar) return;
    const pct = evt.total ? Math.min(100, (evt.received / evt.total) * 100) : 0;
    dlBar.classList.remove("hidden");
    dlBar.dataset.state = evt.state || "";
    dlFill.style.width = pct + "%";
    const st = evt.state;
    if (st === "checking") dlMeta.textContent = "checking…";
    else if (st === "adopting") dlMeta.textContent = "adopting copy… " + Math.round(pct) + "%";
    else if (st === "downloading") {
      dlMeta.textContent = `${fmtBytes(evt.received)} / ${fmtBytes(evt.total)} · ${fmtBytes(evt.speed_bps)}/s${evt.eta_secs ? " · " + fmtEta(evt.eta_secs) : ""}`;
    } else if (st === "verifying") dlMeta.textContent = "verifying sha256 · " + Math.round(pct) + "%";
    else if (st === "ready") {
      dlMeta.textContent = "verified ✓ sha256";
      dlFill.style.width = "100%";
      setTimeout(() => dlBar.classList.add("hidden"), 1400);
    } else if (st === "error") {
      dlMeta.textContent = "download failed";
      toast("Model download failed", "error");
    }
  }

  function setSession(id) {
    conv.sessionId = id;
    const el1 = $("#statusSession");
    if (el1) el1.textContent = `session ${id} · autosave`;
    const el2 = $("#termSession");
    if (el2) el2.textContent = `session ${id}`;
  }

  function clearConversation() {
    setBusy(false);
    feed.innerHTML = "";
    conv.col = null;
    conv.textEl = null;
    conv.text = "";
    conv.cards.clear();
    conv.gates.clear();
  }

  /* ---------- context ring / status bar (shared by turn_done, boot, session_opened) ---------- */
  function setContext(used, context) {
    const pct = context ? Math.round((used / context) * 100) : 0;
    const ring = $("#ctxRing");
    if (ring) { ring.style.setProperty("--p", String(pct)); $("span", ring).textContent = pct + "%"; }
    const u = $("#ctxUsed");
    if (u) u.textContent = `${used.toLocaleString("en-US")} / ${context.toLocaleString("en-US")}`;
    const st = $("#statusTokens");
    if (st) st.textContent = `${fmtTokens(used)} / ${fmtTokens(context)} tokens`;
  }

  /* ---------- sidebar: session list (host is the source of truth) ---------- */
  const sessionListEl = $("#sessionList");
  const sessionSearch = $("#sessionSearch");
  let sessionsList = [];

  function timeAgo(ms) {
    if (!ms) return "";
    const d = Math.max(0, Date.now() - ms);
    const m = Math.floor(d / 60000), h = Math.floor(d / 3600000);
    if (m < 1) return "now";
    if (m < 60) return `${m}m`;
    if (h < 24) return `${h}h`;
    if (h < 48) return "yest";
    return new Date(ms).toLocaleDateString("en-US", { weekday: "short" });
  }

  function renderSessions(list) {
    sessionsList = Array.isArray(list) ? list : [];
    const q = (sessionSearch?.value || "").trim().toLowerCase();
    const items = sessionsList.filter(s =>
      !q || String(s.title || "").toLowerCase().includes(q) || String(s.id).includes(q));
    sessionListEl.innerHTML = "";
    if (!items.length) {
      sessionListEl.append(el(`<div class="session-empty">${q ? "No matching sessions" : "No saved sessions yet"}</div>`));
      return;
    }
    for (const s of items) {
      const b = el(`<button class="session${s.id === conv.sessionId ? " active" : ""}" data-id="${esc(String(s.id))}">
        <span class="s-dot"></span><span class="s-title"></span><span class="s-time"></span></button>`);
      $(".s-title", b).textContent = s.title || "New session";
      b.title = s.title || "New session";
      $(".s-time", b).textContent = timeAgo(s.updated_ms);
      sessionListEl.append(b);
    }
  }

  /* ---------- chat feed rebuilt from a stored conversation ---------- */
  function restoredToolCard(b) {
    const isExa = String(b.name || "").startsWith("web_");
    const card = toolCard(b.args || "—", false, isExa ? "mcp" : "term", b.name || "tool");
    const out = $(".term-out", card);
    const text = String(b.output || "").replace(/\n$/, "");
    if (text) {
      for (const line of text.split("\n")) {
        const ln = el(`<span class="ln"></span>`);
        ln.textContent = line;
        out.append(ln);
      }
    }
    const meta = $(".tool-meta", card);
    const chip = $(".chip", meta), dur = $(".dur", meta);
    chip.className = b.ok ? "chip ok" : "chip err";
    chip.textContent = b.exit_code != null ? "exit " + b.exit_code : (b.ok ? "ok" : "error");
    dur.textContent = fmtDur(b.duration_ms || 0);
    card.dataset.state = b.ok ? "done" : "fail";
    return card;
  }

  function renderHistory(blocks) {
    let col = null;               // assistant group for a run of non-user blocks
    const close = () => { col = null; };
    for (const b of blocks || []) {
      if (b.kind === "user") {
        close();
        appendUser(b.text || "");
        continue;
      }
      if (!col) {
        col = assistantShell();
        col.append(el(`<div class="byline">Kerang</div>`));
      }
      if (b.kind === "assistant") {
        if (String(b.text || "").trim()) {
          const m = el(`<div class="md"></div>`);
          m.innerHTML = md(b.text);
          col.append(m);
        }
      } else if (b.kind === "tool") {
        col.append(restoredToolCard(b));
      }
    }
  }

  function renderEmpty() {
    feed.append(el(`<div class="feed-empty"><b>What should we do?</b>Ask Kerang to inspect the project, run a command, or search the web.</div>`));
  }

  function openSession(evt) {
    clearConversation();
    if (evt.session_id) setSession(evt.session_id);
    const used = evt.prompt_tokens || 0, ctx = evt.context_tokens || 0;
    setContext(used, ctx || 32768);
    const cached = $("#ctxCached");
    if (cached) cached.textContent = "—";
    if ((evt.history || []).length) renderHistory(evt.history);
    else renderEmpty();
    feed.scrollTop = feed.scrollHeight;
    renderSessions(sessionsList);   // active dot follows the opened session
  }

  window.kerang.on(evt => {
    switch (evt.type) {
      case "status":
        if (evt.state === "ready") toast("Model ready");
        else if (evt.state === "error") toast("Model failed to start", "error");
        break;
      case "toast":
        toast(evt.text, evt.kind || "info");
        break;
      case "download":
        onDownload(evt);
        break;
      case "turn_started":
        setBusy(true);
        endText();          // next deltas go into a fresh block
        ensureCol();
        setByline("thinking…");
        break;
      case "reasoning":
        setByline(`thinking · ${evt.tokens} tok`);
        break;
      case "delta": {
        const col = ensureCol();
        if (!conv.textEl) {
          conv.textEl = el(`<div class="md stream caret"></div>`);
          conv.textEl.style.marginTop = "2px";
          col.append(conv.textEl);
          setByline("answering");
        }
        conv.text += evt.text;
        conv.textEl.innerHTML = md(conv.text);
        if (nearBottom()) feed.scrollTop = feed.scrollHeight;
        break;
      }
      case "tool_started":
        onToolStarted(evt);
        break;
      case "tool_output":
        onToolOutput(evt);
        break;
      case "tool_done":
        onToolDone(evt);
        break;
      case "approval_requested":
        onApprovalRequested(evt);
        break;
      case "approval_resolved":
        onApprovalResolved(evt);
        break;
      case "turn_done":
        onTurnDone(evt);
        break;
      case "notice":
        note(evt.text);
        break;
      case "error":
        note(evt.message, "err");
        break;
      case "session_opened":
        openSession(evt);
        break;
      case "sessions":
        renderSessions(evt.sessions);
        break;
    }
  });

  $("#stopBtn").addEventListener("click", () => {
    window.kerang.send({ type: "stop" });
    toast("Stopping…");
  });

  $("#composer").addEventListener("submit", async e => {
    e.preventDefault();
    const text = input.value.trim();
    if (!text) return;
    if (conv.busy) { toast("Still working — press the stop button first"); return; }
    input.value = "";
    autosize();
    $(".feed-empty")?.remove();
    appendUser(text);
    finishMessage();
    window.kerang.send({ type: "prompt", text });
  });

  /* ---------- sidebar sessions ---------- */
  $("#sessionList").addEventListener("click", e => {
    const s = e.target.closest(".session");
    if (!s) return;
    const id = s.dataset.id;
    if (!id || id === conv.sessionId) return;
    $$("#sessionList .session").forEach(x => x.classList.toggle("active", x === s));
    window.kerang.send({ type: "switch_session", id });
    showView("chat");
  });
  sessionSearch?.addEventListener("input", () => renderSessions(sessionsList));

  $("#newSession").addEventListener("click", () => {
    window.kerang.send({ type: "new_session" });
    showView("chat");
    input.focus();
  });

  /* ---------- theme ---------- */
  function toggleTheme() {
    root.dataset.theme = root.dataset.theme === "dark" ? "light" : "dark";
    try { localStorage.setItem("kerang-theme", root.dataset.theme); } catch {}
  }
  $("#themeBtn").addEventListener("click", toggleTheme);
  try {
    const saved = localStorage.getItem("kerang-theme");
    if (saved) root.dataset.theme = saved;
  } catch {}

  /* ---------- hyperparameters (editable, persisted) ---------- */
  const hpInputs = $$(".hp-in");
  const hpState = $("#hpState");
  const HP_KEY = "kerang-hyperparams";
  let hpDefaults = hpInputs.map(el => el.value);
  let hpTimer = null;

  function hpSave() {
    hpState.textContent = "saved ✓";
    hpState.classList.remove("dirty");
    try { localStorage.setItem(HP_KEY, JSON.stringify(hpInputs.map(el => el.value))); } catch {}
    clearTimeout(hpTimer);
    hpTimer = setTimeout(() => { hpState.textContent = "auto-saved"; }, 1400);
  }
  hpInputs.forEach(el => {
    el.addEventListener("input", () => { hpState.textContent = "editing…"; hpState.classList.add("dirty"); });
    el.addEventListener("change", hpSave);
  });
  $("#hpReset").addEventListener("click", () => {
    hpInputs.forEach((el, i) => { el.value = hpDefaults[i]; });
    hpSave();
    hpState.textContent = "reset to defaults ✓";
    clearTimeout(hpTimer);
    hpTimer = setTimeout(() => { hpState.textContent = "auto-saved"; }, 1800);
  });
  try {
    const saved = JSON.parse(localStorage.getItem(HP_KEY) || "null");
    if (Array.isArray(saved) && saved.length === hpInputs.length)
      hpInputs.forEach((el, i) => { if (typeof saved[i] === "string") el.value = saved[i]; });
  } catch {}

  /* ---------- hyperparameters: push changes to the host ---------- */
  function hpPayload() {
    const num = (v, d) => { const n = parseFloat(String(v).replace(/[^0-9.\-]/g, "")); return Number.isFinite(n) ? n : d; };
    const get = label => hpInputs.find(el => el.getAttribute("aria-label") === label);
    const topKRaw = String(get("top_k")?.value || "off").trim();
    const topK = /^off$|^$/i.test(topKRaw) ? null : parseInt(topKRaw, 10);
    return {
      temperature: num(get("temperature")?.value, 1.0),
      top_p: num(get("top_p")?.value, 0.95),
      top_k: Number.isFinite(topK) ? topK : null,
      min_p: num(get("min_p")?.value, 0.05),
      repeat_penalty: num(get("repeat_penalty")?.value, 1.0),
      max_tokens: Math.round(num(get("max_tokens")?.value, 2048)),
      thinking: String(get("thinking")?.value || "low"),
      reasoning_budget: Math.round(num(get("reasoning_budget")?.value, 512)),
    };
  }
  const _hpSave = hpSave;
  hpSave = function () {
    _hpSave();
    window.kerang.send({ type: "set_hyper_params", hyperparams: hpPayload() });
  };

  /* ---------- boot from the host ---------- */
  function applyHyperParams(hp) {
    if (!hp) return;
    hpInputs.forEach(el => {
      const key = el.getAttribute("aria-label");
      if (!key || !(key in hp)) return;
      const v = hp[key];
      el.value = key === "reasoning_budget" ? `${v} tok` : (v == null ? "off" : String(v));
    });
    hpDefaults = hpInputs.map(el => el.value);
  }

  window.kerang.on(evt => {
    if (evt.type !== "boot") return;
    if (evt.workspace) {
      const sub = $("#pathSub");
      if (sub) sub.textContent = evt.workspace.replace(/^(\/Users\/[^/]+|[A-Z]:\\Users\\[^\\]+)/i, "~");
    }
    applyHyperParams(evt.hyperparams);
    openSession(evt);
    renderSessions(evt.sessions || []);
    if (evt.autoprompt) {
      input.value = evt.autoprompt;
      $("#composer").requestSubmit();
    }
  });
  window.kerang.send({ type: "ready" });

  /* ---------- terminal view ---------- */
  const termScroll = $("#termScroll");
  const termCmd = $("#termCmd");
  const PROMPT = `<span class="u">ukung@macbook</span> <span class="p">~/D/E/llm/kerang</span> %`;

  function termLine(html) {
    const d = document.createElement("div");
    d.innerHTML = html;
    termScroll.append(d);
    termScroll.scrollTop = termScroll.scrollHeight;
  }

  termLine(`<span class="dim">Last login: Thu Dec 18 15:39:12 on ttys003</span>`);
  termLine(`${PROMPT} <span class="c">cargo run --release</span>`);
  termLine(`<span class="dim">   Finished</span> <span class="ok">release</span> <span class="dim">profile [optimized] target(s) in 0.42s</span>`);
  termLine(`<span class="dim">    Running</span> \`target/release/kerang\``);
  termLine(`<span class="p">[kerang]</span> window up · 1440×900 · vibrancy under-window`);
  termLine(`${PROMPT} <span class="cur"></span>`);

  const MOCK = {
    pwd: "~/Documents/Experiment/llm/kerang",
    whoami: "ukung",
    ls: "Cargo.toml   Cargo.lock   README.md   src/   target/",
    date: new Date().toString().slice(0, 33),
    help: "mock terminal — try: ls · pwd · whoami · date · clear · cargo build --release",
    "cargo build --release": `<span class="dim">   Finished</span> <span class="ok">release</span> <span class="dim">profile [optimized] target(s) in 0.11s</span>`,
  };

  $("#termForm").addEventListener("submit", e => {
    e.preventDefault();
    const cmd = termCmd.value.trim();
    termCmd.value = "";
    if (!cmd) return;
    const pending = termScroll.lastElementChild;
    if (pending && pending.querySelector(".cur")) pending.remove();
    termLine(`${PROMPT} <span class="c">${esc(cmd)}</span>`);
    if (cmd === "clear") { termScroll.innerHTML = ""; termLine(`${PROMPT} <span class="cur"></span>`); return; }
    const out = MOCK[cmd];
    if (out) termLine(out);
    else if (cmd.startsWith("echo ")) termLine(esc(cmd.slice(5)));
    else termLine(`<span class="err">zsh: command not found: ${esc(cmd.split(" ")[0])}</span> <span class="dim">(mock — di app asli, ini jalan beneran)</span>`);
    termLine(`${PROMPT} <span class="cur"></span>`);
  });

  /* ---------- collapsible sections (sidebar navs + inspector cards) ---------- */
  document.addEventListener("click", e => {
    const navBtn = e.target.closest('[data-toggle="nav"]');
    if (navBtn) {
      const nav = navBtn.closest("nav");
      const collapsed = nav.dataset.collapsed === "true";
      nav.dataset.collapsed = String(!collapsed);
      navBtn.setAttribute("aria-expanded", String(collapsed));
      try { localStorage.setItem("kerang-nav-" + (nav.getAttribute("aria-label") || ""), String(!collapsed)); } catch {}
      return;
    }
    const ch = e.target.closest('[data-toggle="card"]');
    if (ch) {
      const card = ch.closest(".card");
      const collapsed = card.dataset.collapsed === "true";
      card.dataset.collapsed = String(!collapsed);
      const key = "kerang-card-" + (ch.textContent.trim().slice(0, 20));
      try { localStorage.setItem(key, String(!collapsed)); } catch {}
    }
  });
  try {
    $$('nav[data-collapsed]').forEach(nav => {
      if (localStorage.getItem("kerang-nav-" + (nav.getAttribute("aria-label") || "")) === "true") {
        nav.dataset.collapsed = "true";
        $('[data-toggle="nav"]', nav)?.setAttribute("aria-expanded", "false");
      }
    });
    $$(".card").forEach(card => {
      const h = $('[data-toggle="card"]', card);
      if (!h) return;
      const key = "kerang-card-" + (h.textContent.trim().slice(0, 20));
      const saved = localStorage.getItem(key);
      if (saved === "true" || saved === "false") card.dataset.collapsed = saved;
    });
  } catch {}

  /* ---------- drawers ---------- */
  const leftBtn = $("#leftDrawerBtn");
  const rightBtn = $("#rightDrawerBtn");
  function setDrawer(side, open) {
    root.dataset[side] = open ? "open" : "closed";
    const btn = side === "left" ? leftBtn : rightBtn;
    btn.setAttribute("aria-pressed", String(open));
    try { localStorage.setItem("kerang-drawer-" + side, open ? "open" : "closed"); } catch {}
  }
  function toggleDrawer(side) { setDrawer(side, root.dataset[side] === "closed"); }
  leftBtn.addEventListener("click", () => toggleDrawer("left"));
  rightBtn.addEventListener("click", () => toggleDrawer("right"));
  try {
    if (localStorage.getItem("kerang-drawer-left") === "closed") setDrawer("left", false);
    if (localStorage.getItem("kerang-drawer-right") === "closed") setDrawer("right", false);
  } catch {}

  /* ---------- command palette ---------- */
  const palette = $("#palette");
  const palInput = $("#palInput");
  const palItems = $$(".pal-item", palette);

  function openPalette() {
    palette.classList.add("open");
    palInput.value = "";
    filterPalette("");
    setTimeout(() => palInput.focus(), 10);
  }
  function closePalette() { palette.classList.remove("open"); }
  function filterPalette(q) {
    q = q.trim().toLowerCase();
    let first = null;
    palItems.forEach(it => {
      const hit = !q || it.textContent.toLowerCase().includes(q);
      it.style.display = hit ? "" : "none";
      it.classList.remove("sel");
      if (hit && !first) first = it;
    });
    if (first) first.classList.add("sel");
  }
  palInput.addEventListener("input", () => filterPalette(palInput.value));
  palInput.addEventListener("keydown", e => {
    if (e.key === "Escape") return closePalette();
    const visible = palItems.filter(it => it.style.display !== "none");
    let idx = visible.findIndex(it => it.classList.contains("sel"));
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!visible.length) return;
      idx = e.key === "ArrowDown" ? (idx + 1) % visible.length : (idx - 1 + visible.length) % visible.length;
      visible.forEach(it => it.classList.toggle("sel", it === visible[idx]));
      visible[idx].scrollIntoView({ block: "nearest" });
    } else if (e.key === "Enter") {
      e.preventDefault();
      const pick = visible[idx] || visible[0];
      if (pick) runAction(pick.dataset.action);
    }
  });
  palette.addEventListener("mousedown", e => { if (e.target === palette) closePalette(); });
  palItems.forEach(it => it.addEventListener("click", () => runAction(it.dataset.action)));

  function setOpenAll(open) {
    $$(".tool").forEach(c => {
      c.dataset.open = String(open);
      const h = $(".tool-head", c);
      if (h) h.setAttribute("aria-expanded", String(open));
    });
  }

  function runAction(action) {
    closePalette();
    if (action === "theme") toggleTheme();
    if (action === "new") $("#newSession").click();
    if (action === "focus") { showView("chat"); setTimeout(() => input.focus(), 30); }
    if (action === "collapse") setOpenAll(false);
    if (action === "expand") setOpenAll(true);
    if (action === "diff") showView("diff");
    if (action === "terminal") { showView("terminal"); setTimeout(() => termCmd.focus(), 30); }
  }

  $("#paletteBtn").addEventListener("click", openPalette);

  document.addEventListener("keydown", e => {
    const mod = e.metaKey || e.ctrlKey;
    if (mod && e.key.toLowerCase() === "k") { e.preventDefault(); palette.classList.contains("open") ? closePalette() : openPalette(); }
    else if (mod && e.shiftKey && e.key.toLowerCase() === "l") { e.preventDefault(); toggleTheme(); }
    else if (mod && e.altKey && e.key.toLowerCase() === "s") { e.preventDefault(); toggleDrawer("left"); }
    else if (mod && e.altKey && e.key.toLowerCase() === "i") { e.preventDefault(); toggleDrawer("right"); }
    else if (mod && e.key === "/") { e.preventDefault(); showView("chat"); input.focus(); }
    else if (e.key === "Escape") {
      closePalette();
      if (conv.busy) $("#stopBtn").click();
    }
  });

  /* ---------- native window drag (transparent titlebar) ---------- */
  $(".titlebar").addEventListener("mousedown", e => {
    if (e.target.closest("button, input, select")) return;
    window.kerang.send({ type: "drag_window" });
  });

  if (navigator.userAgent.includes("Windows")) {
    document.documentElement.classList.add("win");
    for (const el of document.querySelectorAll("[title], kbd")) {
      const fix = s => s.replace(/⌘/g, "Ctrl+").replace(/⌥/g, "Alt+").replace(/⇧/g, "Shift+");
      if (el.title) el.title = fix(el.title);
      if (el.tagName === "KBD") el.textContent = fix(el.textContent);
    }
  }

  autosize();
  // start at the latest message (only matters on short windows)
  if (feed.scrollHeight > feed.clientHeight) scrollBottom(false);
})();