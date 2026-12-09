// OXIDE phone: pairs with the PC through the QR link, then shows chats, live replies,
// approvals and HALT. Talks only to the same origin (the PC's remote listener).
'use strict';

const store = {
  get token() { return localStorage.getItem('oxide.token') || ''; },
  set token(v) { v ? localStorage.setItem('oxide.token', v) : localStorage.removeItem('oxide.token'); },
  get device() { try { return JSON.parse(localStorage.getItem('oxide.device') || 'null'); } catch { return null; } },
  set device(v) { localStorage.setItem('oxide.device', JSON.stringify(v)); },
  get outbox() { try { return JSON.parse(localStorage.getItem('oxide.outbox') || '[]'); } catch { return []; } },
  set outbox(v) { localStorage.setItem('oxide.outbox', JSON.stringify(v)); },
  get size() { return localStorage.getItem('oxide.size') || 'normal'; },
  set size(v) { localStorage.setItem('oxide.size', v); },
};

const S = {
  sessions: [], current: null, stream: {}, ws: null, wsTry: 0, online: false, gates: new Map(), pairCode: '',
  // Chat sync: which machine this phone talks to, whether the PC is linked, prompts held for it.
  peer: { role: 'pc', configured: false, pc_online: false, queued: {} },
  held: {}, // session id → texts the server holds until the PC is back
  schedules: [], schedOpen: false, // scheduled tasks screen
};
const HOME_LABEL = { server: 'SERVER', pc: 'PC' };
const $ = (sel) => document.querySelector(sel);
const view = $('#view');

const DRIVERS = [
  ['auto', 'Auto (best with quota left)'], ['claude_cli', 'Claude Code'], ['codex_cli', 'Codex'],
  ['antigravity_cli', 'Antigravity'], ['gemini_cli', 'Gemini CLI'], ['open_code_cli', 'OpenCode'],
  ['groq_api', 'Groq'], ['mock', 'Mock (test)'],
];
const DRIVER_NAME = Object.fromEntries(DRIVERS.map(([k, v]) => [k, v.replace(/ \(.*/, '')]));
const GATE_NAME = { shell_command: 'RUN A COMMAND', file_write: 'WRITE A FILE', pc_control: 'CONTROL YOUR PC', browser_action: 'USE THE BROWSER', mcp_tool: 'USE A TOOL' };
const BUSY = new Set(['thinking', 'running']);

function esc(s) {
  return String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
}
function ago(t) {
  if (!t) return '';
  const s = Math.max(0, (Date.now() - new Date(t).getTime()) / 1000);
  if (s < 60) return 'now';
  if (s < 3600) return Math.floor(s / 60) + 'm';
  if (s < 86400) return Math.floor(s / 3600) + 'h';
  return Math.floor(s / 86400) + 'd';
}
let toastTimer;
function toast(msg) {
  const t = $('#toast'); t.textContent = msg; t.classList.add('show');
  clearTimeout(toastTimer); toastTimer = setTimeout(() => t.classList.remove('show'), 2600);
}

/* ---------- size: normal / big / huge ---------- */
function applySize() { document.documentElement.dataset.size = store.size; }
applySize();

/* ---------- API ---------- */
class Unpaired extends Error {}
async function api(path, opts = {}) {
  const res = await fetch(path, {
    ...opts,
    headers: { 'Content-Type': 'application/json', Authorization: 'Bearer ' + store.token, ...(opts.headers || {}) },
  });
  if (res.status === 401) { onUnpaired(); throw new Unpaired('This phone is no longer paired.'); }
  const body = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(body.error || body.message || `HTTP ${res.status}`);
  return body;
}

function onUnpaired() {
  store.token = '';
  if (S.ws) { S.ws.onclose = null; S.ws.close(); S.ws = null; }
  renderPair('This phone was removed in OXIDE, or the PC was reset. Pair it again.');
}

/* ---------- pairing ---------- */
function readPairLink() {
  const h = new URLSearchParams(location.hash.slice(1));
  const code = (h.get('pair') || '').toUpperCase();
  // Drop the one-time code from the address bar and history.
  if (location.hash) history.replaceState(null, '', location.pathname);
  return code;
}

// The Windows long-path prefix (`\\?\C:\...`) is noise on a phone screen.
const cleanPath = (p) => String(p || '').replace(/^\\\\\?\\/, '');

function guessName() {
  const ua = navigator.userAgent;
  const m = ua.match(/Android [\d.]+; ([^;)]+?)(?: Build|\))/);
  if (m && !/^K$/.test(m[1])) return m[1].trim();
  if (/iPhone/.test(ua)) return 'iPhone';
  if (/iPad/.test(ua)) return 'iPad';
  if (/Android/.test(ua)) return 'Android phone';
  return 'Phone';
}

function setHeader({ title = 'OXIDE', back = false, home = true } = {}) {
  $('#title').innerHTML = `<span class="logo" aria-hidden="true"></span><span>${esc(title)}</span>`;
  $('#title').classList.toggle('home', home);
  $('#back-btn').hidden = !back;
  const paired = !!store.token;
  $('#halt-btn').hidden = !paired;
  $('#menu-btn').hidden = !paired;
}

function renderPair(error = '') {
  S.current = null;
  setHeader();
  const code = S.pairCode;
  view.innerHTML = `
    <div class="pad">
      <div class="hero">
        <div class="big-logo" aria-hidden="true"></div>
        <h2>Pair this phone</h2>
        <div class="muted">On your PC: OXIDE → Settings → <b>07 / DEVICES</b> → <b>+ CHAT ONLY</b> or <b>+ FULL ACCESS</b>, then scan the QR code with your camera, or type the code here.</div>
      </div>
      <form id="pair-form" autocomplete="off">
        <label class="field"><span>Pairing code</span>
          <input id="pair-code" class="code-in" inputmode="text" autocapitalize="characters" spellcheck="false" maxlength="11" placeholder="XXXXX-XXXXX" value="${esc(code ? code.slice(0, 5) + '-' + code.slice(5) : '')}"></label>
        <label class="field"><span>Name for this phone</span>
          <input id="pair-name" maxlength="40" value="${esc(guessName())}"></label>
        <button class="btn primary block" id="pair-go" type="submit">PAIR</button>
        ${error ? `<div class="err">${esc(error)}</div>` : ''}
      </form>
    </div>`;
  $('#pair-form').onsubmit = async (e) => {
    e.preventDefault();
    const btn = $('#pair-go'); btn.disabled = true; btn.textContent = 'PAIRING…';
    try {
      const res = await fetch('/api/pair', {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ code: $('#pair-code').value, device_name: $('#pair-name').value.trim(), platform: 'web' }),
      });
      const body = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(body.error || `HTTP ${res.status}`);
      store.token = body.token; store.device = body.device; S.pairCode = '';
      toast('Paired as ' + body.device.name);
      start();
    } catch (err) {
      renderPair(err.message === 'Failed to fetch' ? 'Can’t reach your PC. Is OXIDE running with remote access on?' : err.message);
    }
  };
  if (code) $('#pair-name').focus(); else $('#pair-code').focus();
}

/* ---------- live connection ---------- */
function setOnline(on) {
  S.online = on;
  const c = $('#conn');
  c.className = 'conn ' + (on ? 'on' : 'off');
  c.title = on ? 'Connected to your PC' : 'Not connected; retrying';
  if (on) flushOutbox();
}

function connect() {
  if (!store.token || (S.ws && S.ws.readyState <= 1)) return;
  const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
  const ws = new WebSocket(`${proto}//${location.host}/ws?token=${encodeURIComponent(store.token)}`);
  S.ws = ws;
  ws.onopen = async () => { S.wsTry = 0; setOnline(true); await refresh(); };
  ws.onmessage = (e) => { try { onEvent(JSON.parse(e.data)); } catch { /* ignore bad frames */ } };
  ws.onclose = () => {
    setOnline(false);
    if (S.ws !== ws || !store.token) return;
    S.ws = null;
    const wait = Math.min(15000, 800 * 2 ** S.wsTry++);
    setTimeout(connect, wait);
  };
}

async function refreshPeer() {
  try { S.peer = { ...S.peer, ...(await api('/api/peer/status')) }; }
  catch (e) { if (e instanceof Unpaired) throw e; /* an older OXIDE without chat sync */ }
  setPcDot();
}

function setPcDot() {
  const d = $('#pc-dot');
  d.hidden = S.peer.role !== 'server';
  d.classList.toggle('on', !!S.peer.pc_online);
  d.title = S.peer.pc_online ? 'Your PC is connected to the server' : 'Your PC is offline; PC chats wait for it';
}

/** Machine that runs a chat; chats from before sync run where they are stored. */
function homeOf(s) { return s.home || (S.peer.role === 'server' ? 'server' : 'pc'); }
const syncOn = () => S.peer.role === 'server' || S.peer.configured;

function homePill(s) {
  if (!syncOn()) return '';
  const h = homeOf(s);
  const n = S.peer.queued?.[s.id] || 0;
  if (h === 'pc' && n > 0) return `<span class="pill home wait">WAITING FOR PC · ${n}</span>`;
  return `<span class="pill home ${h}">${HOME_LABEL[h]}</span>`;
}

async function refresh() {
  try {
    await refreshPeer();
    S.sessions = await api('/api/sessions');
    if (S.current) S.current = await api(`/api/sessions/${S.current.id}`);
    collectGates();
    render();
  } catch (e) { if (!(e instanceof Unpaired)) toast(e.message); }
}

function collectGates() {
  S.gates.clear();
  for (const s of S.sessions) {
    for (const t of s.timeline || []) {
      if (t.type === 'gate' && !t.request.resolved) S.gates.set(t.request.gate_id, t.request);
    }
  }
}

function upsertSession(s) {
  const i = S.sessions.findIndex(x => x.id === s.id);
  if (i >= 0) S.sessions[i] = s; else S.sessions.unshift(s);
  if (S.current && S.current.id === s.id) {
    // Imported chats come without their timeline; keep the one already loaded.
    S.current = s.timeline_lazy ? { ...s, timeline: S.current.timeline } : s;
  }
  if (!BUSY.has(s.status)) delete S.stream[s.id];
}

function onEvent(m) {
  switch (m.event) {
    case 'session_created':
    case 'session_updated':
      upsertSession(m.session); collectGates(); render(); break;
    case 'assistant_delta':
      S.stream[m.session_id] = (S.stream[m.session_id] || '') + m.chunk;
      if (S.current?.id === m.session_id) renderStream(); break;
    case 'timeline_appended':
      if (S.current?.id === m.session_id) {
        // A synced copy of the chat may already hold this entry (chats that run on the PC).
        if (m.entry.id && S.current.timeline.some(e => e.id === m.entry.id)) break;
        S.current.timeline.push(m.entry);
        if (m.entry.type === 'assistant_message') delete S.stream[m.session_id];
        renderChat(false);
      }
      break;
    case 'approval_requested':
      S.gates.set(m.request.gate_id, m.request);
      if (navigator.vibrate) navigator.vibrate([60, 40, 60]);
      render(); break;
    case 'approval_resolved':
      S.gates.delete(m.gate_id);
      if (S.current) for (const t of S.current.timeline) if (t.type === 'gate' && t.request.gate_id === m.gate_id) t.request.resolved = m.decision;
      render(); break;
    case 'session_deleted':
      S.sessions = S.sessions.filter(s => s.id !== m.session_id);
      if (S.current?.id === m.session_id) S.current = null;
      render(); break;
    case 'pc_control_halted':
      toast('PC control is off.'); break;
    case 'schedules_changed':
      if (S.schedOpen) loadSchedules().then(() => { if (S.schedOpen && !S.current) renderSchedules(); });
      break;
    case 'peer_status':
      S.peer = { ...S.peer, pc_online: m.pc_online, queued: m.queued || {} };
      for (const id of Object.keys(S.held)) if (!S.peer.queued[id]) delete S.held[id];
      setPcDot(); render(); break;
  }
}

/* ---------- outbox: prompts typed while the PC is unreachable ---------- */
function queuePrompt(sessionId, text) {
  const id = (crypto.randomUUID && crypto.randomUUID()) || String(Date.now()) + Math.random();
  store.outbox = [...store.outbox, { client_msg_id: id, session_id: sessionId, text }];
}
let flushing = false;
async function flushOutbox() {
  if (flushing || !store.outbox.length) return;
  flushing = true;
  try {
    for (const m of store.outbox) {
      try { await api('/api/outbox', { method: 'POST', body: JSON.stringify(m) }); }
      catch (e) { if (e instanceof TypeError) break; /* still offline */ }
      store.outbox = store.outbox.filter(x => x.client_msg_id !== m.client_msg_id);
    }
    if (!store.outbox.length) toast('Queued messages sent.');
  } finally { flushing = false; render(); }
}

/* ---------- rendering ---------- */
function render() {
  if (!store.token) return renderPair();
  if (S.current) renderChat(false); else if (S.schedOpen) renderSchedules(); else renderList();
}

function statusPill(s) {
  if ([...S.gates.values()].some(g => g.session_id === s.id)) return '<span class="pill gate">APPROVE</span>';
  const st = s.status;
  const cls = BUSY.has(st) ? 'busy' : st === 'needs_approval' ? 'gate' : st === 'error' ? 'error' : st === 'ready_to_review' ? 'done' : '';
  const label = { thinking: 'THINKING', running: 'WORKING', needs_approval: 'APPROVE', ready_to_review: 'DONE', error: 'ERROR', merged: 'MERGED', idle: 'IDLE' }[st] || st;
  return `<span class="pill ${cls}">${esc(label)}</span>`;
}

function gateCard(g, withLink) {
  const owner = S.sessions.find(s => s.id === g.session_id);
  return `
    <div class="gate-card" data-gate="${esc(g.gate_id)}">
      <div class="kind">⚠ WANTS TO ${esc(GATE_NAME[g.kind] || g.kind)}</div>
      <div class="sum">${esc(g.summary)}</div>
      ${g.detail ? `<pre>${esc(g.detail)}</pre>` : ''}
      ${withLink && owner ? `<button class="chat-link" data-open="${esc(owner.id)}">in “${esc(owner.name)}”</button>` : ''}
      <div class="acts" style="margin-top:10px;">
        <button class="btn primary" data-decide="approve_once">ALLOW ONCE</button>
        <button class="btn danger" data-decide="deny">DENY</button>
        <button class="btn wide" data-decide="approve_session">ALLOW FOR THIS CHAT</button>
      </div>
    </div>`;
}

function renderList() {
  $('#composer')?.remove();
  setHeader();
  const sessions = S.sessions.filter(s => !s.archived)
    .sort((a, b) => (b.pinned - a.pinned) || (new Date(b.updated_at) - new Date(a.updated_at)));
  const gates = [...S.gates.values()];
  const queued = store.outbox.length;
  view.innerHTML = `
    ${gates.length ? `<div class="pad" style="padding-bottom:4px;"><h1 style="margin-top:0;">Waiting for you (${gates.length})</h1><div class="gates">${gates.map(g => gateCard(g, true)).join('')}</div></div>` : ''}
    <div class="fab-row">
      <input id="find" type="search" placeholder="Search chats" aria-label="Search chats">
      <button class="btn primary" id="new-chat">+ NEW</button>
    </div>
    ${queued ? `<div class="queued" style="padding-top:8px;">${queued} message${queued > 1 ? 's' : ''} waiting to send</div>` : ''}
    <div id="list">${sessionRows(sessions)}</div>`;
  $('#find').oninput = (e) => {
    const q = e.target.value.toLowerCase();
    $('#list').innerHTML = sessionRows(sessions.filter(s => s.name.toLowerCase().includes(q)));
  };
  $('#new-chat').onclick = openNewChat;
}

function sessionRows(list) {
  if (!list.length) return `<div class="empty">${S.online ? 'No chats yet. Tap + NEW.' : 'Connecting to your PC…'}</div>`;
  return list.map(s => `
    <button class="row" data-open="${esc(s.id)}">
      <div class="main">
        <div class="name">${s.pinned ? '◆ ' : ''}${esc(s.name)}</div>
        <div class="sub">${esc(DRIVER_NAME[s.driver] || s.driver)} · ${esc((s.repo_path || '').split(/[\\/]/).pop())} · ${ago(s.updated_at)}</div>
      </div>
      ${homePill(s)}${statusPill(s)}
    </button>`).join('');
}

/* minimal, safe markdown: code fences, inline code, bold, links */
function md(text) {
  const parts = String(text || '').split(/```[^\n]*\n?([\s\S]*?)(?:```|$)/);
  return parts.map((p, i) => {
    if (i % 2) return `<pre><code>${esc(p.replace(/\n$/, ''))}</code></pre>`;
    return p.split(/\n{2,}/).filter(x => x.trim()).map(para => '<p>' + esc(para)
      .replace(/`([^`\n]+)`/g, '<code>$1</code>')
      .replace(/\*\*([^*\n]+)\*\*/g, '<b>$1</b>')
      .replace(/(https?:\/\/[^\s<]+[^\s<.,;:!?)\]])/g, '<a href="$1" target="_blank" rel="noopener noreferrer">$1</a>')
      .replace(/\n/g, '<br>') + '</p>').join('');
  }).join('');
}

function entryHtml(t) {
  switch (t.type) {
    case 'user_prompt': return `<div class="msg user">${esc(t.text)}</div>`;
    case 'assistant_message':
      return `<div class="msg bot">${md(t.text)}<div class="meta">${esc(DRIVER_NAME[t.driver] || t.driver || '')}${t.model ? ' · ' + esc(t.model) : ''}</div></div>`;
    case 'tool_call':
      return `<details class="tool"><summary><span class="${t.ok ? '' : 'bad'}">${t.ok ? '▸' : '✕'} ${esc(t.tool_name)}</span> ${esc(t.detail)}</summary>${t.output ? `<pre>${esc(t.output)}</pre>` : ''}</details>`;
    case 'thinking':
      return t.summary ? `<details class="tool"><summary>◌ thought for ${Math.round((t.duration_ms || 0) / 1000)}s</summary><pre>${esc(t.summary)}</pre></details>` : '';
    case 'gate':
      return t.request.resolved
        ? `<div class="resolved">${t.request.resolved === 'deny' ? '✕ denied' : '✓ allowed'}: ${esc(t.request.summary)}</div>`
        : gateCard(t.request, false);
    default: return '';
  }
}

/** Timeline HTML with a divider wherever the chat moved to the other machine. */
function timelineHtml(entries) {
  let last = null;
  return entries.map(t => {
    let divider = '';
    if (t.type === 'user_prompt' && t.origin) {
      if (last && last !== t.origin) divider = `<div class="moved">CONTINUED ON ${HOME_LABEL[t.origin] || esc(t.origin)}</div>`;
      last = t.origin;
    }
    return divider + entryHtml(t);
  }).join('');
}

function renderChat(scroll = true) {
  const s = S.current; if (!s) return renderList();
  setHeader({ title: s.name, back: true, home: false });
  const held = S.held[s.id] || [];
  const box = view.querySelector('.timeline');
  const atBottom = !box || view.scrollHeight - view.scrollTop - view.clientHeight < 80;
  const busy = BUSY.has(s.status);
  const queued = store.outbox.filter(m => m.session_id === s.id).length;
  const keep = $('#prompt')?.value || '';
  view.innerHTML = `
    <div class="timeline">
      ${timelineHtml(s.timeline || []) || (held.length ? '' : '<div class="empty">Say something to start.</div>')}
      ${held.map(t => `<div class="msg user held">${esc(t)}<div class="meta">queued · runs when your PC is back</div></div>`).join('')}
      <div id="stream"></div>
      <div class="small muted mono" style="text-align:center;">${homePill(s)} ${esc(DRIVER_NAME[s.driver] || s.driver)} · ${esc(s.autonomy.replace('_', ' '))} · ${statusPill(s)}</div>
    </div>`;
  let comp = $('#composer');
  if (!comp) {
    comp = document.createElement('div');
    comp.id = 'composer';
    document.body.insertBefore(comp, $('#toast'));
  }
  comp.innerHTML = `
    ${queued ? `<div class="queued">${queued} waiting to send when your PC is back</div>` : ''}
    <form class="composer" id="send-form">
      <textarea id="prompt" rows="1" placeholder="Message ${esc(DRIVER_NAME[s.driver] || 'the agent')}…" aria-label="Message"></textarea>
      ${busy ? '<button type="button" class="btn danger" id="stop">STOP</button>' : '<button class="btn primary" type="submit" aria-label="Send">SEND</button>'}
    </form>`;
  const ta = $('#prompt'); ta.value = keep; grow(ta);
  ta.oninput = () => grow(ta);
  $('#send-form').onsubmit = (e) => { e.preventDefault(); sendPrompt(); };
  if (busy) $('#stop').onclick = () => api(`/api/sessions/${s.id}/stop`, { method: 'POST' }).catch(e => toast(e.message));
  renderStream();
  if (scroll || atBottom) view.scrollTop = view.scrollHeight;
}

function renderStream() {
  const el = $('#stream'); if (!el || !S.current) return;
  const text = S.stream[S.current.id];
  el.innerHTML = text ? `<div class="msg bot streaming">${md(text)}</div>` : '';
  if (view.scrollHeight - view.scrollTop - view.clientHeight < 160) view.scrollTop = view.scrollHeight;
}

function grow(ta) { ta.style.height = 'auto'; ta.style.height = Math.min(140, ta.scrollHeight) + 'px'; }

async function sendPrompt() {
  const ta = $('#prompt'); const text = ta.value.trim(); if (!text || !S.current) return;
  const id = S.current.id;
  ta.value = ''; grow(ta);
  try {
    const r = await api(`/api/sessions/${id}/prompt`, { method: 'POST', body: JSON.stringify({ text, attachments: [] }) });
    if (r.status === 'queued') {
      // The server keeps it and hands it to the PC when it reconnects.
      S.held[id] = [...(S.held[id] || []), text];
      await refreshPeer(); // the server's own count (its live update may come before or after this)
      toast('Your PC is offline. It runs when the PC is back.');
    } else if (r.status === 'forwarded') {
      S.current = r.session;
    } else {
      S.current = r;
    }
    renderChat(true);
  } catch (e) {
    if (e instanceof Unpaired) return;
    if (e instanceof TypeError) { queuePrompt(id, text); toast('Your PC is offline. Sent when it’s back.'); renderChat(true); }
    else { ta.value = text; toast(e.message); }
  }
}

async function openChat(id) {
  if (!S.current) history.pushState({ chat: id }, '');
  const listed = S.sessions.find(s => s.id === id);
  if (listed) { S.current = { ...listed, timeline: listed.timeline_lazy ? [] : listed.timeline }; renderChat(true); }
  try { S.current = await api(`/api/sessions/${id}`); renderChat(true); }
  catch (e) { if (!(e instanceof Unpaired)) toast(e.message); }
}

function closeChat() {
  S.current = null;
  $('#composer')?.remove();
  renderList();
}

async function decide(gateId, decision, btn) {
  btn.closest('.acts').querySelectorAll('button').forEach(b => { b.disabled = true; });
  try {
    await api(`/api/gates/${gateId}/resolve`, { method: 'POST', body: JSON.stringify({ decision }) });
    S.gates.delete(gateId);
    toast(decision === 'deny' ? 'Denied.' : 'Allowed.');
    render();
  } catch (e) {
    btn.closest('.acts').querySelectorAll('button').forEach(b => { b.disabled = false; });
    if (!(e instanceof Unpaired)) toast(e.message);
  }
}

/* ---------- sheets ---------- */
function sheet(html) {
  const bg = document.createElement('div');
  bg.className = 'sheet-bg';
  bg.innerHTML = `<div class="sheet" role="dialog" aria-modal="true">${html}</div>`;
  bg.onclick = (e) => { if (e.target === bg) bg.remove(); };
  document.body.appendChild(bg);
  return bg;
}

async function openNewChat() {
  let workspaces = [];
  try { workspaces = await api('/api/workspaces'); } catch (e) { if (e instanceof Unpaired) return; }
  const here = S.peer.role === 'server' ? 'server' : 'pc';
  // Folders a chat on `target` can use: workspaces of this machine, folders of its chats.
  const foldersFor = (target) => {
    const ws = target === here ? workspaces : [];
    const known = new Set(ws.map(w => cleanPath(w.path).toLowerCase()));
    const recent = [...new Set(S.sessions.filter(s => !syncOn() || homeOf(s) === target).map(s => s.repo_path)
      .filter(p => p && !known.has(cleanPath(p).toLowerCase())))];
    const list = [...new Map([...ws.map(w => [w.path, w.name]), ...recent.map(p => [p, p.split(/[\\/]/).pop()])]).entries()];
    // An empty path means the home folder of that machine.
    return syncOn() ? [['', 'Home folder'], ...list] : list;
  };
  let target = syncOn() ? 'server' : here;
  if (target === 'server' && S.peer.role !== 'server' && !S.peer.connected) target = here;
  const folderOptions = () => {
    const f = foldersFor(target);
    return f.map(([p, n]) => `<option value="${esc(p)}">${esc(n)}${p ? ' — ' + esc(cleanPath(p)) : ''}</option>`).join('') || '<option value="">(add a workspace in OXIDE first)</option>';
  };
  const pcUp = S.peer.role === 'server' ? S.peer.pc_online : true;
  const serverUp = S.peer.role === 'server' ? true : !!S.peer.connected;
  const bg = sheet(`
    <h2>NEW CHAT</h2>
    <form id="new-form">
      ${syncOn() ? `<label class="field"><span>Run on</span>
        <div class="seg" id="nc-on">
          <button type="button" class="btn ${target === 'server' ? 'primary' : ''}" data-on="server" ${serverUp ? '' : 'disabled'}>SERVER</button>
          <button type="button" class="btn ${target === 'pc' ? 'primary' : ''}" data-on="pc" ${pcUp ? '' : 'disabled'}>PC${pcUp ? '' : ' · OFFLINE'}</button>
        </div></label>` : ''}
      <label class="field"><span id="nc-folder-label">Folder on ${target === 'server' ? 'the server' : 'your PC'}</span>
        <select id="nc-folder">${folderOptions()}</select></label>
      <label class="field"><span>Agent</span>
        <select id="nc-driver">${DRIVERS.map(([k, v]) => `<option value="${k}">${esc(v)}</option>`).join('')}</select></label>
      <label class="field"><span>Permissions</span>
        <select id="nc-auto">
          <option value="ask">Ask before changes</option>
          <option value="auto_edit" selected>Edit files, ask for the rest</option>
          <option value="full_auto">Do anything (careful)</option>
        </select></label>
      <label class="field"><span>Name (optional)</span><input id="nc-name" maxlength="80" placeholder="New chat"></label>
      <button class="btn primary block" id="nc-go" type="submit" ${foldersFor(target).length ? '' : 'disabled'}>START</button>
    </form>`);
  bg.querySelectorAll('[data-on]').forEach(b => b.onclick = () => {
    target = b.dataset.on;
    bg.querySelectorAll('[data-on]').forEach(x => x.classList.toggle('primary', x === b));
    bg.querySelector('#nc-folder').innerHTML = folderOptions();
    bg.querySelector('#nc-folder-label').textContent = 'Folder on ' + (target === 'server' ? 'the server' : 'your PC');
    bg.querySelector('#nc-go').disabled = !foldersFor(target).length;
  });
  bg.querySelector('#new-form').onsubmit = async (e) => {
    e.preventDefault();
    try {
      const s = await api('/api/sessions', { method: 'POST', body: JSON.stringify({
        name: bg.querySelector('#nc-name').value.trim() || null,
        repo_path: bg.querySelector('#nc-folder').value,
        driver: bg.querySelector('#nc-driver').value,
        autonomy: bg.querySelector('#nc-auto').value,
        model: null, isolate_worktree: syncOn() ? false : null,
        ...(syncOn() ? { run_on: target } : {}),
      }) });
      bg.remove();
      if (s.status === 'forwarded') { toast('Starting on your ' + (target === 'pc' ? 'PC' : 'server') + '…'); return; }
      upsertSession(s); openChat(s.id);
    } catch (err) { if (!(err instanceof Unpaired)) toast(err.message); }
  };
}

function chatMenuHtml(s) {
  if (!s || !syncOn()) return '';
  const h = homeOf(s);
  const pcUp = S.peer.role === 'server' ? S.peer.pc_online : true;
  const to = h === 'pc' ? 'server' : 'pc';
  const off = to === 'pc' && !pcUp;
  return `
    <h2>THIS CHAT</h2>
    <div class="muted small sheet-note">Runs on the ${h === 'pc' ? 'PC' : 'server'}.</div>
    <button class="btn block" id="move-home" data-to="${to}" ${off ? 'disabled' : ''}>CONTINUE ON ${HOME_LABEL[to]}${off ? ' · PC OFFLINE' : ''}</button>
    <div class="sheet-gap"></div>`;
}

function openMenu() {
  const d = store.device || {};
  const chat = S.current;
  const bg = sheet(`
    ${chatMenuHtml(chat)}
    <button class="btn block" id="open-sched">SCHEDULED TASKS</button>
    <div class="sheet-gap"></div>
    <h2>THIS PHONE</h2>
    <div class="muted small" style="margin-bottom:14px;">${esc(d.name || 'Phone')} · ${d.scope === 'full' ? 'full access' : 'chat only'} · ${S.online ? 'connected' : 'offline'}</div>
    <label class="field"><span>Size</span>
      <div class="seg" id="size-seg">
        ${[['normal', 'NORMAL'], ['big', 'BIG'], ['huge', 'HUGE']].map(([k, v]) => `<button class="btn ${store.size === k ? 'primary' : ''}" data-size="${k}">${v}</button>`).join('')}
      </div>
    </label>
    <div class="muted small" style="margin:14px 0;">To add this to your home screen, use your browser's menu → <b>Install app</b> or <b>Add to Home Screen</b>.</div>
    <button class="btn danger block" id="unpair">FORGET THIS PC</button>
    <div class="muted small" style="margin-top:8px;">To cut access completely, remove this phone in OXIDE → Settings → DEVICES on your PC.</div>`);
  bg.querySelector('#open-sched').onclick = () => { bg.remove(); openSchedules(); };
  const mv = bg.querySelector('#move-home');
  if (mv) mv.onclick = async () => {
    mv.disabled = true;
    try {
      const s = await api(`/api/sessions/${chat.id}/home`, { method: 'POST', body: JSON.stringify({ to: mv.dataset.to }) });
      bg.remove();
      if (s && s.id) { upsertSession(s); if (S.current?.id === s.id) S.current = s; }
      toast('Continuing on the ' + (mv.dataset.to === 'pc' ? 'PC' : 'server') + '.');
      render();
    } catch (e) { mv.disabled = false; if (!(e instanceof Unpaired)) toast(e.message); }
  };
  bg.querySelectorAll('[data-size]').forEach(b => b.onclick = () => {
    store.size = b.dataset.size; applySize();
    bg.querySelectorAll('[data-size]').forEach(x => x.classList.toggle('primary', x === b));
  });
  bg.querySelector('#unpair').onclick = () => {
    if (!confirm('Forget this PC on this phone? You will need a new pairing code.')) return;
    bg.remove(); store.token = ''; store.outbox = [];
    if (S.ws) { S.ws.onclose = null; S.ws.close(); S.ws = null; }
    $('#composer')?.remove(); renderPair();
  };
}

/* ---------- scheduled tasks ---------- */
// Tasks that start a chat on a timer. Each runs on one machine (its home); the list is the
// same on the PC and the server.
const TIMING_HINT = 'daily 09:00 · every 30m · 0 9 * * *';
const here = () => (S.peer.role === 'server' ? 'server' : 'pc');
const schedHome = (t) => t.home || here();
const machineName = (h) => (h === 'pc' ? 'your PC' : 'the server');

async function loadSchedules() {
  try { S.schedules = await api('/api/schedules'); }
  catch (e) { if (!(e instanceof Unpaired)) toast(e.message); }
}

async function openSchedules() {
  S.current = null;
  S.schedOpen = true;
  history.pushState({ sched: true }, '');
  renderSchedules();
  await loadSchedules();
  if (S.schedOpen) renderSchedules();
}

function closeSchedules() {
  S.schedOpen = false;
  renderList();
}

function schedPills(t) {
  const h = schedHome(t);
  const home = syncOn() ? `<span class="pill home ${h}">${HOME_LABEL[h]}</span>` : '';
  const state = t.running ? '<span class="pill busy">RUNNING</span>' : t.enabled ? '' : '<span class="pill">OFF</span>';
  return home + state;
}

function schedRows() {
  const list = [...(S.schedules || [])].sort((a, b) => a.name.localeCompare(b.name));
  if (!list.length) return '<div class="empty">No scheduled tasks yet. Tap + NEW.</div>';
  return list.map(t => `
    <button class="row" data-sched="${esc(t.id)}">
      <div class="main">
        <div class="name">${esc(t.name)}</div>
        <div class="sub">${esc(t.schedule)} · ${esc(DRIVER_NAME[t.driver] || t.driver)} · ${t.last_run_at ? 'ran ' + ago(t.last_run_at) : 'not run yet'}</div>
        ${t.last_summary ? `<div class="sub">${esc(t.last_summary)}</div>` : ''}
      </div>
      ${schedPills(t)}
    </button>`).join('');
}

function renderSchedules() {
  $('#composer')?.remove();
  setHeader({ title: 'SCHEDULED', back: true, home: false });
  view.innerHTML = `
    <div class="fab-row">
      <div class="muted small grow">Tasks that start a chat on a timer.</div>
      <button class="btn primary" id="new-sched">+ NEW</button>
    </div>
    <div id="list">${schedRows()}</div>`;
  $('#new-sched').onclick = () => openSchedule(null);
}

// Folders a task on `target` can use: that machine's default folder, folders of its chats.
function schedFolders(target, current) {
  const seen = new Set();
  const out = [['', `Default folder on ${machineName(target)}`]];
  for (const s of S.sessions) {
    const p = s.repo_path;
    if (!p || (syncOn() && homeOf(s) !== target) || seen.has(p)) continue;
    seen.add(p);
    out.push([p, p.split(/[\\/]/).pop() + ' — ' + cleanPath(p)]);
  }
  if (current && !seen.has(current)) out.push([current, cleanPath(current)]);
  return out;
}

function openSchedule(t) {
  const isNew = !t;
  const task = t || { name: '', schedule: 'daily 09:00', prompt: '', repo_path: '', driver: 'claude_cli', enabled: true };
  let target = isNew ? (syncOn() ? 'server' : here()) : schedHome(task);
  const pcUp = S.peer.role === 'server' ? S.peer.pc_online : true;
  const serverUp = S.peer.role === 'server' ? true : !!S.peer.connected;
  const other = target === 'pc' ? 'server' : 'pc';
  const otherUp = other === 'pc' ? pcUp : serverUp;
  const folderOptions = () => schedFolders(target, isNew ? '' : task.repo_path)
    .map(([p, n]) => `<option value="${esc(p)}" ${p === (isNew ? '' : task.repo_path) ? 'selected' : ''}>${esc(n)}</option>`).join('');
  const bg = sheet(`
    <h2>${isNew ? 'NEW SCHEDULED TASK' : 'SCHEDULED TASK'}</h2>
    <form id="sched-form">
      ${isNew && syncOn() ? `<label class="field"><span>Runs on</span>
        <div class="seg two" id="st-on">
          <button type="button" class="btn ${target === 'server' ? 'primary' : ''}" data-on="server" ${serverUp ? '' : 'disabled'}>SERVER</button>
          <button type="button" class="btn ${target === 'pc' ? 'primary' : ''}" data-on="pc" ${pcUp ? '' : 'disabled'}>PC${pcUp ? '' : ' · OFFLINE'}</button>
        </div></label>` : ''}
      ${!isNew && syncOn() ? `<div class="muted small sheet-note">Runs on ${machineName(target)}.${task.running ? ' Running now.' : ''}</div>` : ''}
      <label class="field"><span>Name</span><input id="st-name" maxlength="80" value="${esc(task.name)}" required></label>
      <label class="field"><span>When</span><input id="st-when" value="${esc(task.schedule)}" placeholder="${TIMING_HINT}" required>
        <span class="muted small">${TIMING_HINT}. Times are in your phone's time zone.</span></label>
      <label class="field"><span>What to do</span><textarea id="st-prompt" rows="4" required>${esc(task.prompt)}</textarea></label>
      <label class="field"><span id="st-folder-label">Folder on ${machineName(target)}</span>
        <select id="st-folder">${folderOptions()}</select></label>
      <label class="field"><span>Agent</span>
        <select id="st-driver">${DRIVERS.map(([k, v]) => `<option value="${k}" ${k === task.driver ? 'selected' : ''}>${esc(v)}</option>`).join('')}</select></label>
      <label class="check"><input type="checkbox" id="st-on-off" ${task.enabled ? 'checked' : ''}> On</label>
      <button class="btn primary block" type="submit">SAVE</button>
      ${isNew ? '' : `
        <div class="sheet-gap"></div>
        <button type="button" class="btn block" id="st-run" ${task.running ? 'disabled' : ''}>RUN NOW</button>
        ${syncOn() ? `<button type="button" class="btn block" id="st-move" ${otherUp && !task.running ? '' : 'disabled'}>MOVE TO ${HOME_LABEL[other]}${otherUp ? '' : ' · OFFLINE'}</button>` : ''}
        <button type="button" class="btn danger block" id="st-delete">DELETE</button>`}
    </form>`);
  const q = (sel) => bg.querySelector(sel);
  bg.querySelectorAll('[data-on]').forEach(b => b.onclick = () => {
    target = b.dataset.on;
    bg.querySelectorAll('[data-on]').forEach(x => x.classList.toggle('primary', x === b));
    q('#st-folder').innerHTML = folderOptions();
    q('#st-folder-label').textContent = 'Folder on ' + machineName(target);
  });
  const act = async (fn, done) => {
    try { await fn(); bg.remove(); if (done) toast(done); await loadSchedules(); if (S.schedOpen) renderSchedules(); }
    catch (e) { if (!(e instanceof Unpaired)) toast(e.message); }
  };
  q('#sched-form').onsubmit = (e) => {
    e.preventDefault();
    const body = {
      ...(isNew ? {} : task),
      id: isNew ? '00000000-0000-0000-0000-000000000000' : task.id,
      name: q('#st-name').value.trim(),
      schedule: q('#st-when').value.trim(),
      prompt: q('#st-prompt').value.trim(),
      repo_path: q('#st-folder').value,
      driver: q('#st-driver').value,
      enabled: q('#st-on-off').checked,
      tz: Intl.DateTimeFormat().resolvedOptions().timeZone,
      ...(isNew && syncOn() ? { home: target } : {}),
    };
    act(() => api('/api/schedules', { method: 'POST', body: JSON.stringify(body) }), 'Saved.');
  };
  if (isNew) return;
  q('#st-run').onclick = () => act(
    () => api(`/api/schedules/${task.id}/run`, { method: 'POST' }),
    `Starting on ${machineName(target)}. The result opens as a [SCHED] chat.`);
  const mv = q('#st-move');
  if (mv) mv.onclick = () => act(
    () => api(`/api/schedules/${task.id}/home`, { method: 'POST', body: JSON.stringify({ to: other }) }),
    `Now runs on ${machineName(other)}.`);
  q('#st-delete').onclick = () => {
    if (!confirm(`Delete “${task.name}”?`)) return;
    act(() => api(`/api/schedules/${task.id}`, { method: 'DELETE' }), 'Deleted.');
  };
}

/* ---------- global handlers ---------- */
document.addEventListener('click', (e) => {
  const open = e.target.closest('[data-open]');
  if (open) { openChat(open.dataset.open); return; }
  const sch = e.target.closest('[data-sched]');
  if (sch) { const t = S.schedules.find(x => x.id === sch.dataset.sched); if (t) openSchedule(t); return; }
  const dec = e.target.closest('[data-decide]');
  if (dec) decide(dec.closest('[data-gate]').dataset.gate, dec.dataset.decide, dec);
});
$('#back-btn').onclick = () => {
  if (history.state?.chat || history.state?.sched) return history.back();
  if (S.current) closeChat(); else if (S.schedOpen) closeSchedules();
};
$('#menu-btn').onclick = openMenu;
$('#halt-btn').onclick = async () => {
  try { await api('/api/pc-control/halt', { method: 'POST' }); toast('PC control stopped.'); }
  catch (e) { if (!(e instanceof Unpaired)) toast(e.message); }
};
window.addEventListener('popstate', () => {
  if (S.current) { S.current = null; $('#composer')?.remove(); render(); }
  else if (S.schedOpen) closeSchedules();
});
document.addEventListener('visibilitychange', () => { if (!document.hidden && store.token) { connect(); refresh(); } });
setInterval(() => { if (!S.current && !S.schedOpen && store.token) renderListTimesOnly(); }, 60000);
function renderListTimesOnly() { if (!document.querySelector('#find')?.value) render(); }

function start() {
  if (!store.token) return renderPair();
  setHeader();
  view.innerHTML = '<div class="empty">Connecting to your PC…</div>';
  connect();
}

if ('serviceWorker' in navigator) navigator.serviceWorker.register('sw.js').catch(() => {});
S.pairCode = readPairLink();
if (S.pairCode && store.token) {
  // A fresh QR scan while already paired: offer to pair again (e.g. after a reset).
  if (confirm('Pair this phone again with the new code?')) store.token = '';
}
start();
