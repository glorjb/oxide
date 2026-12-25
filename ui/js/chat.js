// The open chat: its header and messages. Each message is its own keyed element and is only
// rebuilt when it changes, so long chats stay fast while a reply streams in.
import { api } from './api.js';
import { html, baseName, cleanPath, duration, errorSummary, filePathsIn, plural, previewKind } from './util.js';
import { markdown } from './markdown.js';
import { $, $$, put, on, toast, confirmBox, copyText } from './ui.js';
import { icon, avatar } from './icons.js';
import { S, prefs, view, redraw, active, isBusy, chatTitle, agentName, appName, assistantOf, upsertChat, chatById, chatDir, failedInChat } from './state.js';
import { homeBadge, openChat, loadTimeline } from './sidebar.js';
import { drawHome } from './home.js';
import { drawDiagrams } from './diagram.js';

/* ---------- Header ---------- */
view('header', () => {
  const c = active();
  const settings = S.view === 'settings';
  const a = c && assistantOf(c);
  put($('#chat-head'), settings ? html`<h1>Settings</h1>` : c ? html`
    ${a ? avatar(a.avatar, 24) : ''}
    <h1 title="${chatTitle(c)}">${chatTitle(c)}</h1>
    <button class="btn sm quiet" data-act="folder.reveal" data-path="${chatDir(c)}" title="${chatDir(c)}">${icon('folder', 14)}<span>${baseName(c.repo_path)}</span></button>
    ${c.worktree_path ? html`<span class="tag" title="Works in its own copy: ${cleanPath(c.worktree_path)} (${c.branch})">separate copy</span>` : ''}
    ${homeBadge(c)}
    <button class="icon-btn" data-act="chat.menu" data-id="${c.id}" aria-label="Chat options" aria-haspopup="menu">${icon('more')}</button>` : html`<h1>New chat</h1>`);
  $('#panel-btn').setAttribute('aria-pressed', String(prefs.panel && !settings));
  $('#panel-btn').hidden = settings;
  $('#halt-btn').hidden = !S.pc.armed;
  document.title = c && !settings ? `${chatTitle(c)} - Oxide` : 'Oxide';
});

/* ---------- Messages ---------- */
/** Turns the timeline into blocks: messages, approvals, and runs of steps folded together. */
export function toBlocks(c, { stream = '', busy = false } = {}) {
  const out = [];
  let steps = null, lastOrigin = null, turnText = '', shown = new Set();
  c.timeline.forEach((e, i) => {
    if (e.type === 'thinking' || (e.type === 'tool_call' && e.tool_name !== 'driver_error')) {
      if (!steps) { steps = { kind: 'steps', key: 's' + e.id, items: [] }; out.push(steps); }
      steps.items.push(e);
      if (e.type === 'tool_call' && e.ok !== false) turnText += '\n' + (e.detail || '');
      return;
    }
    if (e.type !== 'gate' || !e.request?.resolved) steps = null;
    if (e.type === 'user_prompt') {
      if (e.origin && lastOrigin && e.origin !== lastOrigin) out.push({ kind: 'moved', key: 'm' + e.id, to: e.origin });
      lastOrigin = e.origin || lastOrigin;
      turnText = ''; shown = new Set();
      out.push({ kind: 'user', key: e.id, entry: e });
    } else if (e.type === 'assistant_message') {
      // A file gets one chip per turn, under the first message after it was touched.
      const files = filePathsIn((e.text || '') + '\n' + turnText, 24).filter(p => !shown.has(baseName(p).toLowerCase())).slice(0, 8);
      files.forEach(p => shown.add(baseName(p).toLowerCase()));
      turnText = '';
      out.push({ kind: 'reply', key: e.id, entry: e, files, more: c.timeline[i + 1] && c.timeline[i + 1].type !== 'user_prompt', imported: !e.driver && c.source && i < (c.source.entries || 0) });
    } else if (e.type === 'tool_call') {
      const turn = c.timeline.slice(0, i).reverse().find(x => x.type === 'user_prompt')?.turn;
      out.push({ kind: 'error', key: e.id, entry: e, turn });
    } else if (e.type === 'gate' && e.request) {
      if (!e.request.resolved) out.push({ kind: 'gate', key: 'g' + e.request.gate_id, gate: e.request });
      else {
        // An answered approval is one more step of the work around it.
        if (!steps) { steps = { kind: 'steps', key: 'sg' + e.request.gate_id, items: [] }; out.push(steps); }
        steps.items.push(e);
      }
    }
  });
  if (busy) {
    if (stream) out.push({ kind: 'stream', key: 'stream', text: stream });
    else if (!out.some(b => b.kind === 'gate')) out.push({ kind: 'working', key: 'working' });
  }
  return out;
}

/** Steps the engine itself adds. */
const OWN_STEPS = { crash_recovery: 'Interrupted', race_winner: 'Answer kept', council_merge: 'Answers merged', planner_workers: 'Plan finished', auto_router: 'Switched agent' };
const stepLabel = e => e.type === 'thinking' ? 'Thought it through'
  : e.type === 'gate' ? (e.request.resolved === 'deny' ? 'You denied' : 'You approved')
    : OWN_STEPS[e.tool_name] || (e.tool_name || 'Tool').replace(/^mcp__/, '').replace(/^oxide:/, '').replace(/_+/g, ' ');
const stepNote = e => e.type === 'thinking' ? '' : e.type === 'gate' ? e.request.summary : e.detail;

function step(e) {
  const body = e.type === 'thinking' ? e.summary : e.type === 'gate' ? e.request.detail : e.output || '';
  const bad = e.ok === false || e.request?.resolved === 'deny';
  const head = html`<b class="${bad ? 'bad' : ''}">${stepLabel(e)}</b><span>${stepNote(e)}</span>${e.duration_ms ? html`<time>${duration(e.duration_ms)}</time>` : ''}`;
  return body ? html`<details class="step"><summary>${head}</summary><pre>${body}</pre></details>` : html`<div class="step">${head}</div>`;
}

const fileChips = files => files.length ? html`<div class="files">${files.map(p => html`<button class="chip" data-act="preview.open" data-path="${p}" title="${p}">${icon(previewKind(p) === 'image' ? 'eye' : 'file', 14)}${baseName(p)}</button>`)}</div>` : '';

/** What an approval is about, as plain lines: tool arguments arrive as JSON. */
function gateText(g) {
  let args = null;
  try { args = JSON.parse(g.detail); } catch { /* a command or a diff */ }
  if (!args || typeof args !== 'object') return g.summary + (g.detail && g.detail !== g.summary ? '\n\n' + g.detail : '');
  if (typeof args.command === 'string') return args.command;
  const file = args.file_path || args.path || args.notebook_path;
  if (file) {
    const mark = (text, sign) => String(text ?? '').split('\n').map(l => sign + l).join('\n');
    const edits = args.edits || [args];
    return [file, ...edits.flatMap(e => [e.old_string && mark(e.old_string, '- '), (e.new_string ?? e.content ?? e.new_source) != null && mark(e.new_string ?? e.content ?? e.new_source, '+ ')])].filter(Boolean).join('\n');
  }
  const tool = (/^([\w.:-]+)\s*:/.exec(g.summary) || [])[1];
  return [tool && tool.replace(/^mcp__/, '').replace(/_+/g, ' '), ...Object.entries(args).map(([k, v]) => `${k}: ${typeof v === 'string' ? v : JSON.stringify(v)}`)].filter(Boolean).join('\n');
}

const DRAW = {
  user: ({ entry: e }, c, busy) => S.editing === e.id ? html`<div class="msg user editing">
      <textarea id="edit-box" rows="4">${e.text}</textarea>
      <div class="row"><button class="btn primary sm" data-act="msg.resend" data-turn="${e.turn}">Send again</button><button class="btn sm" data-act="msg.edit" data-id="">Cancel</button><small>Replaces everything after this message</small></div></div>`
    : html`<div class="msg user"><div class="bubble">${e.text}</div>
      ${e.attachments?.length ? html`<div class="files">${e.attachments.map(p => html`<button class="chip" data-act="preview.open" data-path="${p}" title="${p}">${icon('attach', 14)}${baseName(p)}</button>`)}</div>` : ''}
      <div class="msg-acts"><button class="icon-btn" data-act="msg.copy" data-id="${e.id}" title="Copy" aria-label="Copy message">${icon('copy')}</button>${
        busy ? '' : html`<button class="icon-btn" data-act="msg.edit" data-id="${e.id}" title="Edit and send again" aria-label="Edit message">${icon('edit')}</button>`}</div></div>`,

  reply: ({ entry: e, files, imported, more }, c, busy) => html`<div class="msg reply ${more ? 'mid' : ''}">
      <div class="md">${markdown(e.text)}</div>${fileChips(files)}
      <div class="msg-acts">
        <button class="icon-btn" data-act="msg.copy" data-id="${e.id}" title="Copy" aria-label="Copy reply">${icon('copy')}</button>
        ${!busy && e.turn ? html`<button class="icon-btn" data-act="msg.retry" data-turn="${e.turn}" title="Try again with ${agentName(c.driver)}" aria-label="Try again">${icon('retry')}</button>` : ''}
        <button class="icon-btn" data-act="msg.fork" data-id="${e.id}" title="New chat from here" aria-label="New chat from here">${icon('fork')}</button>
        ${!busy && e.checkpoint_id ? html`<button class="icon-btn" data-act="msg.rewind" data-cp="${e.checkpoint_id}" title="Go back to this point, files included" aria-label="Go back to this point">${icon('rewind')}</button>` : ''}
        <span class="by" title="${new Date(e.created_at).toLocaleString()}">${e.driver ? agentName(e.driver) : imported ? appName(c.source.app) : ''}${e.model && !['default', 'auto'].includes(e.model) ? ' ' + e.model : ''}, ${new Date(e.created_at).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}</span>
      </div></div>`,

  steps: ({ items }, c, busy, last) => {
    const live = busy && last, tail = items[items.length - 1];
    const ms = items.reduce((n, e) => n + (e.duration_ms || 0), 0);
    const failed = items.filter(e => e.ok === false).length;
    return html`<details class="steps"><summary>${live ? html`<b>${stepLabel(tail)}</b><span>${stepNote(tail)}</span>`
      : html`<b>${items.length === 1 ? stepLabel(items[0]) : `${items.length} steps`}</b><span>${items.length === 1 ? stepNote(items[0]) : failed ? `${failed} failed` : ''}</span>`}${ms > 999 ? html`<time>${duration(ms)}</time>` : ''}</summary>
      <div class="steps-body">${items.map(step)}</div></details>`;
  },

  error: ({ entry: e, turn }, c, busy) => {
    const full = [e.detail, e.output].filter(Boolean).join('\n');
    const who = (/driver error \(([^)]+)\)/.exec(full) || [])[1];
    return html`<div class="notice error">${icon('alert', 18)}<div><strong>${who ? who.replace(/\s*\(.*$/, '') : agentName(c.driver)} stopped with an error</strong><p>${errorSummary(full)}</p>
      <details><summary>Full message</summary><pre>${full}</pre></details>
      <div class="row">${turn && !busy ? html`<button class="btn sm" data-act="msg.retry" data-turn="${turn}">Try again</button>` : ''}<button class="btn sm quiet" data-act="msg.copy" data-id="${e.id}">Copy error</button></div></div></div>`;
  },

  gate: ({ gate: g }) => html`<div class="gate" role="group" aria-label="Approval needed">
      <strong>${{ shell_command: 'Run this command?', file_write: 'Change this file?', pc_control: 'Control your mouse or keyboard?', browser_action: 'Do this in the agent browser?', mcp_tool: 'Use this tool?' }[g.kind] || 'Allow this?'}</strong>
      <pre>${gateText(g)}</pre>
      <div class="row"><button class="btn primary" data-act="gate" data-id="${g.gate_id}" data-answer="approve_once">Allow once <kbd>Y</kbd></button>
        <button class="btn" data-act="gate" data-id="${g.gate_id}" data-answer="approve_session">${{ shell_command: 'Allow commands in this chat', file_write: 'Allow edits in this chat', mcp_tool: 'Allow this tool in this chat' }[g.kind] || 'Allow these in this chat'} <kbd>A</kbd></button>
        <button class="btn danger" data-act="gate" data-id="${g.gate_id}" data-answer="deny">Deny <kbd>N</kbd></button></div></div>`,

  moved: ({ to }) => html`<div class="divider"><span>Continued on ${to === 'pc' ? 'the PC' : 'the server'}</span></div>`,
  stream: ({ text }) => html`<div class="msg reply streaming"><div class="md">${markdown(text)}</div></div>`,
  working: (_, c) => html`<div class="working"><span>${agentName(c.driver)} is working</span><time class="elapsed" data-id="${c.id}"></time>${S.thinking[c.id] ? html`<p>${S.thinking[c.id]}</p>` : ''}</div>`,
};

const signature = (b, busy, last) => [b.kind, busy,
  b.kind === 'steps' ? b.items.length + ':' + (b.items.at(-1).output || '').length + ':' + last : '',
  b.entry ? (b.entry.text || b.entry.output || '').length + ':' + (S.editing === b.entry.id) : '',
  b.text ? b.text.length : '', !!b.more, b.kind === 'working' ? S.thinking[S.activeId] || '' : ''].join('|');

/** Brings `host` in line with `blocks`, touching only what changed. */
export function patch(host, blocks, c, busy) {
  const old = new Map([...host.children].filter(e => e.dataset.key).map(e => [e.dataset.key, e]));
  let cursor = host.firstElementChild;
  blocks.forEach((b, i) => {
    const last = i >= blocks.length - 2;
    const sig = signature(b, busy, last);
    let el = old.get(b.key);
    old.delete(b.key);
    if (!el || el.dataset.sig !== sig) {
      const fresh = document.createElement('div');
      fresh.className = 'block';
      fresh.dataset.key = b.key; fresh.dataset.sig = sig;
      put(fresh, DRAW[b.kind](b, c, busy, last));
      if (el) {
        // Keep what the reader had unfolded.
        const open = $$('details', el).map(d => d.open);
        $$('details', fresh).forEach((d, n) => { d.open = !!open[n]; });
        if (cursor === el) cursor = fresh;
        el.replaceWith(fresh);
      }
      el = fresh;
    }
    if (el === cursor) cursor = el.nextElementSibling;
    else host.insertBefore(el, cursor);
  });
  old.forEach(e => e.remove());
}

let shownId = null;
view('chat', () => {
  redraw('header', 'composer');
  const host = $('#timeline'), c = active();
  $('#chat-view').hidden = S.view !== 'chat';
  $('#settings-view').hidden = S.view !== 'settings';
  if (S.view !== 'chat') return;
  const scroller = $('#scroller');
  const nearEnd = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 140;
  const switched = shownId !== (c?.id || 'home');
  shownId = c?.id || 'home';
  if (switched) host.replaceChildren();
  $('#chat-view').classList.toggle('is-home', !c);
  if (!c) { drawHome(host); return; }
  if (c.timeline_lazy) { put(host, html`<p class="empty">Loading messages…</p>`); return; }
  $$('.empty, .home', host).forEach(e => e.remove());
  const busy = isBusy(c) || c.status === 'needs_approval';
  const blocks = toBlocks(c, { stream: S.stream[c.id], busy });
  patch(host, blocks, c, busy);
  if (c.source && !$('.imported', host)) {
    const el = document.createElement('div');
    el.className = 'imported';
    put(el, html`Imported from ${appName(c.source.app)}. Send a message to carry on with any agent. <button class="link" data-act="import.sync" data-id="${c.id}">Fetch newer messages</button>`);
    host.prepend(el);
  }
  drawDiagrams(host);
  if (switched || nearEnd) scroller.scrollTop = scroller.scrollHeight;
  $('#jump').hidden = switched || nearEnd;
  tick();
});

/** Elapsed time of running chats, updated in place. */
export function tick() {
  $$('.elapsed').forEach(el => {
    const t0 = S.startedAt[el.dataset.id];
    el.textContent = t0 && Date.now() - t0 > 1500 ? duration(Math.round((Date.now() - t0) / 1000) * 1000) : '';
  });
}

/** The second chat, shown in the side panel. */
export function drawSideChat(host) {
  const c = chatById(S.sideId);
  if (!c) { put(host, html`<p class="empty">Open a chat's menu in the list and choose “Open beside this chat”.</p>`); return; }
  if (c.timeline_lazy) { put(host, html`<p class="empty">Loading messages…</p>`); loadTimeline(c); return; }
  if (host.dataset.chat !== c.id) {
    host.dataset.chat = c.id;
    put(host, html`<div class="side-chat"><div class="side-head"><strong>${chatTitle(c)}</strong><button class="btn sm quiet" data-act="side.swap">Make main</button><button class="btn sm quiet" data-act="side.close">Close</button></div>
      <div class="side-scroll"><div class="side-list"></div></div>
      <div class="side-compose"><textarea id="side-prompt" rows="2" placeholder="Message this chat"></textarea><button class="btn primary" data-act="side.send">Send</button></div></div>`);
  }
  const busy = isBusy(c) || c.status === 'needs_approval', scroll = $('.side-scroll', host);
  const nearEnd = scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 140 || !scroll.scrollTop;
  patch($('.side-list', host), toBlocks(c, { stream: S.stream[c.id], busy }), c, busy);
  if (nearEnd) scroll.scrollTop = scroll.scrollHeight;
}

const findEntry = id => S.chats.flatMap(c => c.timeline || []).find(e => e.id === id);
const chatOf = el => (el?.closest('.side-chat') ? chatById(S.sideId) : active());

async function retry(c, turn, text) {
  S.editing = null;
  // Drop the old turn right away; the daemon's version follows over the socket.
  const pos = c.timeline.findIndex(e => e.type === 'user_prompt' && e.turn === turn);
  const kept = text ?? c.timeline[pos]?.text;
  if (pos >= 0) { c.timeline = [...c.timeline.slice(0, pos), { ...c.timeline[pos], id: 'pending', text: kept }]; c.status = 'thinking'; }
  S.startedAt[c.id] = Date.now();
  redraw('chat', 'sidebar', 'panel');
  try { upsertChat(await api(`/sessions/${c.id}/retry`, { body: { turn, text: text ?? null } })); }
  catch (e) { if (!failedInChat(upsertChat(await api(`/sessions/${c.id}`)))) throw e; }
  finally { redraw('chat', 'sidebar', 'panel'); }
}

on({
  'msg.copy': (d, el) => { const e = findEntry(d.id); return copyText(e.text ?? [e.detail, e.output].filter(Boolean).join('\n'), el.classList.contains('icon-btn') ? null : el); },
  'msg.edit': d => { S.editing = d.id || null; redraw('chat'); requestAnimationFrame(() => requestAnimationFrame(() => $('#edit-box')?.focus())); },
  'msg.resend': (d, el) => { const text = $('#edit-box').value.trim(); return text && retry(chatOf(el), Number(d.turn), text); },
  'msg.retry': (d, el) => retry(chatOf(el), Number(d.turn)),
  'msg.fork': async (d, el) => {
    const c = upsertChat(await api(`/sessions/${chatOf(el).id}/fork`, { body: { upto_entry_id: d.id } }));
    await openChat(c.id);
    toast('New chat with the history up to that reply');
  },
  'msg.rewind': async (d, el) => {
    const c = chatOf(el);
    if (!await confirmBox({ title: 'Go back to this point?', text: 'Later messages are removed. In a git folder, files return to how they were after this reply, and files created since are removed. Your current files are saved in git first, so this can be undone.', ok: 'Go back' })) return;
    const { rewind_files: f, ...chat } = await api(`/sessions/${c.id}/rewind/${d.cp}`, { method: 'POST' });
    upsertChat(chat);
    toast(f ? `Back to that point. ${plural(f.restored, 'file')} restored, ${f.deleted} removed. The state before is kept in git` : 'Back to that point. There was no file snapshot for this reply');
    redraw();
  },
  gate: async d => {
    await api(`/gates/${d.id}/resolve`, { body: { decision: d.answer } });
  },
  'code.copy': (d, el) => copyText($('pre', el.closest('.code, .mmd')).textContent, el),
  'chat.jump': () => { const s = $('#scroller'); s.scrollTo({ top: s.scrollHeight, behavior: 'smooth' }); },
  'folder.reveal': d => api('/fs/reveal', { body: { path: d.path } }),
  'side.open': async d => {
    S.sideId = d.id;
    await loadTimeline(chatById(d.id));
    const { showPanel } = await import('./panel.js');
    showPanel('side');
  },
  'side.close': () => { S.sideId = null; redraw('panel'); },
  'side.swap': () => { const was = S.activeId, next = S.sideId; S.sideId = was; openChat(next).then(() => { S.sideId = was; redraw('panel'); }); },
});
export const pendingGate = c => c?.timeline?.findLast?.(e => e.type === 'gate' && e.request && !e.request.resolved)?.request || null;
