// Starts Oxide: draws at once, loads chats first and everything slower afterwards, then
// follows the daemon's event stream.
import { api, socket } from './api.js';
import { html } from './util.js';
import { $, put, on, run, toast, startDelegation, closeMenu, menuOpen, resizer } from './ui.js';
import { icon } from './icons.js';
import { S, prefs, setPref, view, redraw, active, newDraft, upsertChat, chatById, chatTitle, isBusy } from './state.js';
import { forget, loadTimeline } from './sidebar.js';
import { tick, pendingGate } from './chat.js';
import { startComposer, noteCreated, loadPrompts, grow } from './composer.js';
import { loadChanges } from './panel.js';
import './preview.js';
import './browser.js';
import './compare.js';
import './importer.js';
import './palette.js';
import { applyLook, drawBackdrop, native } from './look.js';
import { loadPc, loadAssistants, speak } from './settings.js';

/* ---------- Frame ---------- */
function frame() {
  if (window.ipc) document.body.classList.add('in-app');
  put($('#titlebar'), html`<button class="icon-btn" data-act="sidebar.toggle" title="Chat list (Ctrl+B)" aria-label="Show or hide the chat list">${icon('sidebar')}</button>
    <div id="chat-head"></div><span class="grow"></span>
    <button id="halt-btn" class="btn sm danger" data-act="pc.halt" hidden>Stop PC control</button>
    <button id="panel-btn" class="icon-btn" data-act="panel.toggle" title="Side panel (Ctrl+J)" aria-label="Show or hide the side panel">${icon('panel')}</button>
    <div class="win"><button data-act="win" data-do="min" aria-label="Minimize">${icon('min', 15)}</button><button data-act="win" data-do="max" aria-label="Maximize or restore">${icon('max', 13)}</button><button class="win-x" data-act="win" data-do="close" aria-label="Close">${icon('close', 15)}</button></div>`);
  put($('#side-top'), html`<div class="brand"><span class="mark" aria-hidden="true"></span><strong>Oxide</strong><span id="link" role="status"></span></div>
    <button class="btn new" data-act="chat.new" title="New chat (Ctrl+N)">${icon('plus')}New chat</button>
    <div class="search"><input id="search" type="search" placeholder="Search chats" data-input="list.search" aria-label="Search chats" autocomplete="off"><button class="icon-btn" data-act="list.menu" aria-label="Arrange chats, archive and import" title="Arrange, archive, import" aria-haspopup="menu">${icon('sliders')}</button></div>`);
  put($('#side-foot'), html`<button class="foot" data-act="settings.toggle" title="Settings (Ctrl+,)">${icon('gear')}Settings</button>`);
  document.body.classList.toggle('no-side', !prefs.sidebar);
  document.body.style.setProperty('--side-w', prefs.sidebarW + 'px');
  resizer($('#side-grip'), () => $('#sidebar').offsetWidth, (w, d) => { prefs.sidebarW = Math.max(210, Math.min(420, w + d)); document.body.style.setProperty('--side-w', prefs.sidebarW + 'px'); }, () => setPref({}));
  resizer($('#panel-grip'), () => $('#panel').offsetWidth, (w, d) => { prefs.panelW = Math.max(320, Math.min(innerWidth - 380, w - d)); document.body.style.setProperty('--panel-w', prefs.panelW + 'px'); }, () => setPref({}));
}
view('frame', () => {
  put($('#link'), S.online ? '' : html`<i class="dot error"></i>Reconnecting`);
  $('.foot')?.classList.toggle('on', S.view === 'settings');
  drawBackdrop();
});

on({
  'sidebar.toggle': () => { setPref({ sidebar: !prefs.sidebar }); document.body.classList.toggle('no-side', !prefs.sidebar); },
  'settings.toggle': () => run(S.view === 'settings' ? 'settings.close' : 'settings.open', { tab: S.settingsTab }),
  win: d => native('win:' + d.do),
  'side.send': async () => {
    const box = $('#side-prompt'), text = box.value.trim(), c = chatById(S.sideId);
    if (!text || !c || isBusy(c)) return;
    box.value = '';
    const { sendText } = await import('./composer.js');
    await sendText(c, text);
  },
});
// The tray menu calls this.
window.haltPcControl = () => run('pc.halt');

/* ---------- Keyboard ---------- */
document.addEventListener('keydown', ev => {
  const typing = /^(INPUT|TEXTAREA|SELECT)$/.test(ev.target.tagName) || ev.target.closest?.('.xterm, .web-view');
  if (ev.target.closest?.('.xterm')) return; // Keys in the terminal belong to the shell.
  const key = ev.key.toLowerCase();
  if ((ev.ctrlKey || ev.metaKey) && !ev.altKey && !ev.shiftKey) {
    const act = { n: 'chat.new', k: 'palette.open', b: 'sidebar.toggle', j: 'panel.toggle', ',': 'settings.toggle' }[key];
    if (act) { ev.preventDefault(); run(act); return; }
    if (key === 'f') { ev.preventDefault(); if (!prefs.sidebar) run('sidebar.toggle'); $('#search').select(); $('#search').focus(); return; }
  }
  if (ev.key === 'Escape' && !$('dialog[open]')) {
    if (closeMenu()) return;
    if (S.editing) { run('msg.edit', { id: '' }); return; }
    if (S.search) { $('#search').value = ''; run('list.search', {}, $('#search')); return; }
    if (S.view === 'settings') { run('settings.close'); return; }
    if (isBusy(active())) run('chat.stop');
    return;
  }
  if (!typing && !menuOpen() && !$('dialog[open]') && !ev.ctrlKey && !ev.metaKey && !ev.altKey) {
    const gate = pendingGate(active()), answer = { y: 'approve_once', a: 'approve_session', n: 'deny' }[key];
    if (gate && answer && S.view === 'chat') { ev.preventDefault(); run('gate', { id: gate.gate_id, answer }); }
    else if (key === '/' && S.view === 'chat') { ev.preventDefault(); $('#prompt').focus(); }
  }
});

/* ---------- Events ---------- */
function attention(c, title, body) {
  if (prefs.notify && document.hidden || prefs.notify && !document.hasFocus()) {
    if (window.ipc) native('notify:' + JSON.stringify({ title, body }));
    else if (window.Notification?.permission === 'granted') new Notification(title, { body });
  }
  if (c.id !== S.activeId) c.unread = true;
}
function chime() {
  if (!prefs.chime) return;
  const ctx = new AudioContext();
  [660, 880].forEach((f, i) => {
    const o = ctx.createOscillator(), g = ctx.createGain(), t = ctx.currentTime + i * 0.11;
    o.frequency.value = f; g.gain.setValueAtTime(0.05, t); g.gain.exponentialRampToValueAtTime(0.0001, t + 0.35);
    o.connect(g).connect(ctx.destination); o.start(t); o.stop(t + 0.36);
  });
  setTimeout(() => ctx.close(), 900);
}
/** A full copy of a chat arrived: note starts and finishes, then store it. */
function take(chat) {
  const was = chatById(chat.id), wasBusy = isBusy(was) || was?.status === 'needs_approval';
  if (isBusy(chat) && !wasBusy) S.startedAt[chat.id] ||= Date.now();
  if (chat.timeline_lazy && was && !was.timeline_lazy) { chat.timeline = was.timeline; delete chat.timeline_lazy; }
  chat.unread = was?.unread;
  upsertChat(chat);
  if (wasBusy && !isBusy(chat) && chat.status !== 'needs_approval') {
    delete S.stream[chat.id]; delete S.thinking[chat.id]; delete S.startedAt[chat.id];
    chime();
    attention(chat, chatTitle(chat), chat.status === 'error' ? 'Stopped with an error' : 'Finished');
    if (S.voice?.speak_status_updates) speak(`${chatTitle(chat)} ${chat.status === 'error' ? 'stopped with an error' : 'is finished'}`).catch(() => {});
    if (chat.id === S.activeId) loadChanges().catch(() => {});
    refreshQuotas();
  }
}
const shown = id => id === S.activeId || id === S.sideId;
/** One entry per event the engine sends, by its `event` name. */
export const HANDLE = {
  session_created: m => { take(m.session); noteCreated(m.session); redraw('sidebar'); },
  session_updated: m => { take(m.session); redraw('sidebar', ...(shown(m.session.id) ? ['chat', 'panel'] : [])); },
  session_deleted: m => forget(m.session_id),
  assistant_delta: m => { S.stream[m.session_id] = (S.stream[m.session_id] || '') + m.chunk; if (shown(m.session_id)) redraw('chat', 'panel'); },
  thinking_delta: m => { S.thinking[m.session_id] = String(m.text || '').slice(-160); if (shown(m.session_id)) redraw('chat'); },
  timeline_appended: m => {
    const c = chatById(m.session_id);
    if (!c || c.timeline_lazy) return;
    if (m.entry.type === 'user_prompt') c.timeline = c.timeline.filter(e => e.id !== 'pending');
    if (m.entry.type === 'assistant_message') delete S.stream[c.id];
    const i = c.timeline.findIndex(e => e.id && e.id === m.entry.id);
    if (i >= 0) c.timeline[i] = m.entry; else c.timeline.push(m.entry);
    if (shown(c.id)) redraw('chat', 'panel');
  },
  tasks_updated: m => { const c = chatById(m.session_id); if (c) { c.tasks = m.tasks; if (shown(c.id)) redraw('composer', 'panel'); } },
  approval_requested: async m => {
    const id = m.request?.session_id || m.session_id;
    if (!id) return;
    const c = upsertChat(await api(`/sessions/${id}`));
    attention(c, chatTitle(c), 'Needs your approval');
    redraw('sidebar', 'chat', 'panel');
  },
  approval_resolved: async m => { if (m.session_id) { upsertChat(await api(`/sessions/${m.session_id}`)); redraw('sidebar', 'chat', 'panel'); } },
  quota_updated: () => refreshQuotas(),
  ports_detected: m => { S.ports = m.ports || []; redraw('panel'); },
  schedules_changed: async () => { S.schedules = await api('/schedules'); redraw('settings'); },
  peer_status: async () => { S.peer = await api('/peer/status'); redraw('sidebar', 'header', 'settings'); },
  show_window: () => native('win:show'),
  pc_control_halted: () => { S.pc.armed = false; toast('PC control stopped'); redraw('header', 'settings'); },
};
let quotaTimer = null;
function refreshQuotas() {
  clearTimeout(quotaTimer);
  quotaTimer = setTimeout(async () => { S.quotas = await api('/quotas').catch(() => S.quotas); redraw('sidebar', 'composer', 'chat', 'settings'); }, 800);
}

let wait = 500, first = true;
function listen() {
  const ws = socket('/ws');
  ws.onopen = async () => {
    S.online = true; wait = 500;
    redraw('frame');
    if (!first) { await loadChats().catch(() => {}); redraw(); }
    first = false;
  };
  ws.onmessage = e => {
    let m;
    try { m = JSON.parse(e.data); } catch { return; }
    Promise.resolve(HANDLE[m.event]?.(m)).catch(err => console.error(m.event, err));
  };
  ws.onclose = () => {
    S.online = false; redraw('frame');
    setTimeout(async () => {
      // A request notices a restarted daemon (new token) and reloads the page.
      await api('/health').catch(() => {});
      listen();
    }, wait);
    wait = Math.min(wait * 2, 8000);
  };
}

async function loadChats() {
  const had = new Map(S.chats.map(c => [c.id, c]));
  S.chats = (await api('/sessions')).map(c => { const old = had.get(c.id); return c.timeline_lazy && old && !old.timeline_lazy ? { ...c, timeline: old.timeline, timeline_lazy: false } : c; });
  if (active()) await loadTimeline(active());
}

async function start() {
  startDelegation();
  frame();
  newDraft();
  startComposer();
  applyLook();
  redraw();
  // Drag the window by its title bar.
  for (const bar of [$('#titlebar'), $('#panel-tabs')]) {
    bar.addEventListener('mousedown', ev => { if (ev.button === 0 && !ev.target.closest('button, input')) native('win:drag'); });
    bar.addEventListener('dblclick', ev => { if (!ev.target.closest('button, input')) native('win:max'); });
  }
  $('#side-top').addEventListener('mousedown', ev => { if (ev.target.closest('.brand')) native('win:drag'); });
  addEventListener('resize', () => { drawBackdrop(); grow(); });
  document.addEventListener('visibilitychange', drawBackdrop);
  $('#scroller').addEventListener('scroll', ev => { const s = ev.currentTarget; if (s.scrollHeight - s.scrollTop - s.clientHeight < 140) $('#jump').hidden = true; }, { passive: true });
  setInterval(tick, 1000);
  setInterval(() => redraw('sidebar'), 60000);
  listen();
  $('#prompt').focus();

  try {
    const [, health] = await Promise.all([loadChats(), api('/health')]);
    S.version = health.version; S.online = true;
  } catch (e) { toast(`Oxide's engine did not answer: ${e.message}`, 'error'); }
  redraw();
  // None of these hold the window back; each fills in its part when it arrives.
  const fill = (p, ...names) => p.then(() => redraw(...names)).catch(e => console.warn(e.message));
  fill(loadAssistants());
  fill(api('/quotas').then(r => { S.quotas = r; }));
  fill(api('/models').then(r => { S.models = r; }), 'composer');
  fill(api('/workspaces').then(r => { S.workspaces = r; }), 'sidebar');
  fill(api('/extensions').then(r => { S.extensions = r; if (prefs.theme.startsWith('ext:')) applyLook(); }), 'settings');
  fill(api('/peer/status').then(r => { S.peer = r; }));
  fill(api('/voice').then(r => { S.voice = r; }), 'composer');
  fill(loadPc(), 'header');
  fill(loadPrompts(), 'composer');
  api('/recovery').then(r => { if (r.recovered_ids?.length) toast(`${r.recovered_ids.length === 1 ? 'One chat was' : r.recovered_ids.length + ' chats were'} interrupted last time. Open it to carry on`); }).catch(() => {});
}
start();
