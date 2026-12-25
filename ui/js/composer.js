// The message box: agent, permissions, attachments, dictation, slash commands and sending.
import { api } from './api.js';
import { html, baseName, encodeWav, fillPrompt, parseSlash, plural, tightestWindow, titleFrom, countdown } from './util.js';
import { $, put, on, menu, toast, run, confirmBox } from './ui.js';
import { icon } from './icons.js';
import { S, AGENTS, PERMISSIONS, permissionAbout, prefs, setPref, view, redraw, active, current, isBusy, upsertChat, agentName, quotaOf, syncOn, here, chatDir, chatById, failedInChat } from './state.js';
import { agentState } from './home.js';
import { changeCount } from './panel.js';
import { newChat } from './sidebar.js';

const modelName = m => (!m || ['default', 'auto', 'opencode-default', 'oxide-sim-v1'].includes(m) ? '' : m);

view('composer', () => {
  if (S.view !== 'chat') return;
  const c = active(), t = current();
  if (!t) return;
  const busy = isBusy(c);
  const locked = c?.status === 'needs_approval';
  const box = $('#prompt');
  box.placeholder = locked ? 'Waiting for your answer above' : c ? 'Reply' : 'Describe a task, or type / for commands';
  const n = changeCount();
  const open = (c?.tasks || []).filter(x => !['done', 'skipped'].includes(x.status));
  put($('#composer-top'), html`
    ${c?.tasks?.length && open.length && isBusy(c) ? html`<button class="chip" data-act="panel.tab" data-tab="plan">${icon('plan', 14)}${c.tasks.length - open.length} of ${c.tasks.length} done: ${(open.find(x => x.status === 'in_progress') || open[0]).title}</button>` : ''}
    ${n && !prefs.panel ? html`<button class="chip" data-act="panel.tab" data-tab="changes">${icon('diff', 14)}${plural(n, 'changed file')}</button>` : ''}`);
  put($('#attached'), html`${S.attachments.map((p, i) => html`<span class="chip">${icon('attach', 14)}<span title="${p}">${baseName(p)}</span><button class="x" data-act="attach.drop" data-i="${i}" aria-label="Remove ${baseName(p)}">${icon('close', 12)}</button></span>`)}`);
  const p = PERMISSIONS[t.autonomy] || PERMISSIONS.ask;
  put($('#composer-left'), html`
    <button class="icon-btn" data-act="attach.pick" title="Attach files" aria-label="Attach files">${icon('attach')}</button>
    <button class="btn quiet pick" data-act="agent.menu" aria-haspopup="menu" title="Agent and model">${agentName(t.driver)}${modelName(t.model) ? html`<small>${t.model}</small>` : ''}${icon('chevron', 14)}</button>
    <button class="btn quiet pick ${t.autonomy === 'full_auto' ? 'hot' : ''}" data-act="permission.menu" aria-haspopup="menu" title="${p.about}">${icon('shield', 14)}${p.name}${icon('chevron', 14)}</button>
    <button class="icon-btn" data-act="composer.more" aria-label="More" title="More" aria-haspopup="menu">${icon('sliders')}</button>`);
  const mic = $('#mic');
  mic.classList.toggle('rec', !!rec);
  mic.title = rec ? 'Stop and write it down' : 'Dictate';
  const send = $('#send');
  put(send, busy || locked ? icon('stop', 18) : icon('send', 18));
  send.dataset.act = busy || locked ? 'chat.stop' : 'chat.send';
  send.title = busy || locked ? 'Stop (Esc)' : 'Send (Enter)';
  send.setAttribute('aria-label', busy || locked ? 'Stop' : 'Send');
  send.disabled = !(busy || locked) && !box.value.trim() && !S.attachments.length;
  $('#composer').classList.toggle('busy', busy);
});

/* ---------- Creating and sending ---------- */
let created = null;
/** Called for every new chat the daemon reports, so a chat made on the other machine can be picked up. */
export const noteCreated = c => created?.(c);

/** The open chat, created now if this is still a draft. */
export async function ensureChat(firstMessage) {
  if (active()) return active();
  const d = S.draft;
  const r = await api('/sessions', { body: {
    name: firstMessage ? titleFrom(firstMessage) : null, repo_path: d.repo_path || '', driver: d.driver, model: d.model, autonomy: d.autonomy,
    isolate_worktree: !!d.isolate && !!d.repo_path, run_on: d.run_on || here(),
  } });
  let c = r;
  if (r.status === 'forwarded') {
    toast('Starting the chat on the ' + (d.run_on === 'pc' ? 'PC' : 'server'));
    c = await new Promise((ok, no) => {
      const timer = setTimeout(() => { created = null; no(new Error('The other machine did not answer. Try again')); }, 15000);
      created = x => { if ((x.home || here()) === d.run_on) { clearTimeout(timer); created = null; ok(x); } };
    });
  }
  upsertChat(c);
  S.activeId = c.id;
  if (d.assistant) {
    S.links[c.id] = d.assistant;
    await api(`/sessions/${c.id}/assistant`, { body: { assistant_id: d.assistant } });
  }
  redraw();
  return chatById(c.id);
}

export async function sendText(c, text, attachments = []) {
  // Show the message at once; the daemon's own entry replaces it a moment later.
  c.timeline = [...(c.timeline || []), { type: 'user_prompt', id: 'pending', turn: 0, text, attachments, created_at: new Date().toISOString() }];
  c.status = 'thinking';
  S.startedAt[c.id] = Date.now();
  delete S.stream[c.id];
  redraw('chat', 'sidebar', 'panel');
  try {
    const r = await api(`/sessions/${c.id}/prompt`, { body: { text, attachments } });
    upsertChat(r.session || r);
    if (r.status === 'forwarded') toast('Sent. It runs when the other machine is reachable');
  } catch (e) {
    const now = upsertChat(await api(`/sessions/${c.id}`).catch(() => ({ ...c, status: 'error' })));
    if (!failedInChat(now)) throw e;
  } finally { redraw('chat', 'sidebar', 'panel'); }
}

const drafts = {};
let lastSent = '';
async function send() {
  const box = $('#prompt'), text = box.value.trim();
  if (isBusy(active()) || (!text && !S.attachments.length)) return;
  const cmd = parseSlash(text);
  if (cmd && await runSlash(cmd)) return;
  const files = S.attachments;
  box.value = ''; S.attachments = []; hideSlash(); grow();
  lastSent = text;
  try { await sendText(await ensureChat(text), text, files); }
  catch (e) {
    // Nothing typed is ever lost.
    if (!box.value) { box.value = text; S.attachments = files; grow(); }
    throw e;
  }
}

export function grow() {
  const box = $('#prompt');
  box.style.height = 'auto';
  box.style.height = Math.min(box.scrollHeight, innerHeight * 0.4) + 'px';
}
/** Keeps unsent text with its chat when switching. */
let textOf = 'home';
view('drafts', () => {
  const id = S.activeId || 'home';
  if (id === textOf) return;
  const box = $('#prompt');
  drafts[textOf] = box.value;
  // The first message of a new chat turns "home" into that chat; its text has just been sent.
  box.value = drafts[id] || '';
  textOf = id;
  S.attachments = [];
  grow();
  redraw('composer');
});

/* ---------- Slash commands ---------- */
const COMMANDS = [
  { name: 'new', about: 'Start a new chat', run: () => newChat() },
  { name: 'compare', about: 'Ask several agents and keep the best answer', run: a => run('compare.open', { text: a }) },
  { name: 'plan', about: 'Split a goal over several agents', run: a => { run('panel.tab', { tab: 'plan' }); requestAnimationFrame(() => { const g = $('#plan-goal'); if (g) { g.value = a; g.focus(); } }); } },
  { name: 'compact', about: 'Shorten this chat’s history to free up space', run: () => run('chat.compact') },
  { name: 'export', about: 'Save this chat as Markdown', run: () => S.activeId && run('chat.export', { id: S.activeId }) },
  { name: 'term', about: 'Open the terminal', run: () => run('panel.tab', { tab: 'terminal' }) },
  { name: 'web', about: 'Open an address in the shared browser', run: a => (a ? run('web.open', { url: a }) : run('panel.tab', { tab: 'browser' })) },
];
let shown = [], at = 0;
function matches(text) {
  const m = /^\/([\w-]*)$/.exec(text);
  if (!m) return [];
  const all = [...COMMANDS, ...S.prompts.map(p => ({ name: p.name, about: p.description, prompt: p }))];
  return all.filter(c => c.name.toLowerCase().startsWith(m[1].toLowerCase())).slice(0, 9);
}
function hideSlash() { shown = []; $('#slash').hidden = true; }
function drawSlash() {
  shown = matches($('#prompt').value);
  at = Math.min(at, Math.max(0, shown.length - 1));
  const el = $('#slash');
  el.hidden = !shown.length;
  put(el, html`${shown.map((c, i) => html`<button role="option" aria-selected="${String(!!(i === at))}" data-act="slash.pick" data-i="${i}"><b>/${c.name}</b><span>${c.about}</span></button>`)}`);
}
async function runSlash({ name, args }) {
  const own = COMMANDS.find(c => c.name === name || (name === 'race' && c.name === 'compare'));
  if (own) { $('#prompt').value = ''; hideSlash(); grow(); redraw('composer'); own.run(args); return true; }
  const p = S.prompts.find(x => x.name.toLowerCase() === name);
  if (!p) return false; // Agents have slash commands of their own: pass it on.
  $('#prompt').value = fillPrompt(p.body, args);
  hideSlash(); grow(); redraw('composer');
  return true;
}
export async function loadPrompts() {
  S.prompts = await api('/prompts?repo_path=' + encodeURIComponent(chatDir(current()))).catch(() => []);
}

/* ---------- Dictation: record, convert to WAV, let the daemon transcribe ---------- */
let rec = null;
async function dictate() {
  if (rec) { rec.stop(); return; }
  const v = S.voice || (S.voice = await api('/voice')), st = await api('/voice/status');
  if (v.stt_backend === 'local_whisper' && !(st.whisper_binary && st.whisper_model_found)) {
    toast('Dictation needs a speech engine first', 'info', { label: 'Set up', run: () => run('settings.open', { tab: 'voice' }) });
    return;
  }
  const mic = await navigator.mediaDevices.getUserMedia({ audio: true }).catch(() => { throw new Error('Oxide could not use the microphone. Check Windows privacy settings'); });
  const parts = [];
  rec = new MediaRecorder(mic);
  rec.ondataavailable = e => parts.push(e.data);
  rec.onstop = async () => {
    rec = null;
    mic.getTracks().forEach(t => t.stop());
    redraw('composer');
    const ctx = new AudioContext();
    try {
      toast('Writing it down…');
      const audio = await ctx.decodeAudioData(await new Blob(parts).arrayBuffer());
      const { text } = await api('/voice/stt', { raw: encodeWav(audio.getChannelData(0), audio.sampleRate) });
      const box = $('#prompt');
      box.value = (box.value ? box.value.trimEnd() + ' ' : '') + (text || '').trim();
      grow(); redraw('composer'); box.focus();
    } catch (e) { toast(e.message, 'error'); } finally { ctx.close(); }
  };
  rec.start();
  redraw('composer');
}

/* ---------- Pickers ---------- */
async function setAgent(driver, model) {
  const c = active();
  setPref({ agent: driver, model: { ...prefs.model, [driver]: model || null } });
  if (c) {
    const known = S.models[driver] || [];
    upsertChat(await api(`/sessions/${c.id}/driver`, { body: { driver, model: model || (known.includes('default') ? 'default' : known[0]) || null } }));
  } else Object.assign(S.draft, { driver, model: model || null });
  redraw('composer', 'sidebar');
}

on({
  'chat.send': send,
  'chat.stop': async () => { if (S.activeId) await api(`/sessions/${S.activeId}/stop`, { method: 'POST' }); },
  'chat.compact': async () => {
    if (!S.activeId) return;
    if (!await confirmBox({ title: 'Shorten this chat?', text: 'Older messages are replaced by a summary, so the agent has more room. The full text is not kept in this chat.', ok: 'Shorten' })) return;
    upsertChat(await api(`/sessions/${S.activeId}/compact`, { method: 'POST' }));
    toast('Shortened'); redraw('chat');
  },
  'prompt.input': () => { grow(); drawSlash(); redraw('composer'); },
  'slash.pick': d => { const c = shown[Number(d.i)]; if (c) { $('#prompt').value = '/' + c.name + ' '; hideSlash(); $('#prompt').focus(); if (!c.prompt) runSlash({ name: c.name, args: '' }); } },
  'attach.pick': async () => { const r = await api('/fs/pick-file', { method: 'POST' }); S.attachments.push(...(r?.paths || []).filter(p => !S.attachments.includes(p))); redraw('composer'); },
  'attach.drop': d => { S.attachments.splice(Number(d.i), 1); redraw('composer'); },
  'mic.toggle': dictate,
  'agent.menu': (d, el) => {
    const t = current(), notes = { signin: 'Not signed in', missing: 'Not installed', key: 'Needs a key' };
    const list = Object.keys(AGENTS).filter(k => (k !== 'mock' || prefs.simulator || t.driver === 'mock') && (agentState(k) === 'ready' || k === t.driver));
    const off = Object.keys(AGENTS).filter(k => k !== 'mock' && !list.includes(k));
    const models = (S.models[t.driver] || []).filter(m => modelName(m) || m === 'default');
    menu(el, [
      { title: 'Agent' },
      ...list.map(k => {
        const w = tightestWindow(quotaOf(k)), pct = w?.percent_remaining;
        return { label: AGENTS[k].name, note: AGENTS[k].about || (agentState(k) !== 'ready' ? notes[agentState(k)] : pct != null ? `${Math.round(pct)}% left${w.resets_at ? `, resets in ${countdown(w.resets_at)}` : ''}` : ''), on: k === t.driver, act: 'agent.set', data: { driver: k } };
      }),
      ...(off.length ? [{ label: `${off.length} more need setting up`, icon: 'gear', act: 'settings.open', data: { tab: 'agents' } }] : []),
      ...(t.driver !== 'auto' && models.length > 1 ? ['-', { title: 'Model' }, ...models.map(m => ({ label: modelName(m) || 'Chosen by the agent', on: (t.model || 'default') === m, act: 'model.set', data: { model: m } }))] : []),
    ]);
  },
  'agent.set': d => setAgent(d.driver, prefs.model[d.driver]),
  'model.set': d => setAgent(current().driver, d.model),
  'permission.menu': (d, el) => menu(el, Object.entries(PERMISSIONS).map(([k, p]) => ({ label: p.name, note: permissionAbout(k, current().driver), on: current().autonomy === k, act: 'permission.set', data: { mode: k } }))),
  'permission.set': async d => {
    const c = active();
    if (d.mode === 'full_auto' && !await confirmBox({ title: 'Give full access?', text: 'The agent runs commands and changes files without asking. Use this in a separate copy, or in a folder you can afford to lose.', ok: 'Give full access', danger: true })) return;
    if (c) upsertChat(await api(`/sessions/${c.id}/autonomy`, { body: { autonomy: d.mode } }));
    else { S.draft.autonomy = d.mode; if (d.mode !== 'full_auto') setPref({ permission: d.mode }); }
    redraw('composer');
  },
  'composer.more': (d, el) => {
    const c = active();
    menu(el, [
      { label: 'Compare agents', note: 'Ask several at once, keep the best answer', icon: 'compare', act: 'compare.open', data: { text: '' } },
      { label: 'Plan and delegate', note: 'Split a goal over several agents', icon: 'plan', act: 'panel.tab', data: { tab: 'plan' } },
      '-',
      ...(c ? [{ label: 'Change folder', icon: 'folder', act: 'folder.menu2' }, { label: 'Shorten history', icon: 'compact', act: 'chat.compact' }] : [
        { label: 'Work in a separate copy', note: 'Git folders only. Your files change when you merge', on: !!S.draft.isolate, act: 'draft.isolate' },
        ...(syncOn() ? [{ label: 'Run on the server', note: 'Keeps going when this PC is off', on: (S.draft.run_on || here()) === 'server', act: 'draft.where' }] : []),
      ]),
    ], { wide: true });
  },
  'folder.menu2': () => run('folder.menu', {}, $('[data-act="composer.more"]')),
  'draft.isolate': () => { S.draft.isolate = !S.draft.isolate; setPref({ isolate: S.draft.isolate }); toast(S.draft.isolate ? 'This chat will work in a separate copy' : 'This chat will work directly in the folder'); },
  'draft.where': () => { S.draft.run_on = (S.draft.run_on || here()) === 'server' ? 'pc' : 'server'; toast(S.draft.run_on === 'server' ? 'This chat will run on the server' : 'This chat will run on the PC'); },
});

export function startComposer() {
  const box = $('#prompt');
  box.addEventListener('keydown', ev => {
    if (ev.isComposing) return;
    if (shown.length) {
      if (ev.key === 'ArrowDown' || ev.key === 'ArrowUp') { ev.preventDefault(); at = (at + (ev.key === 'ArrowDown' ? 1 : -1) + shown.length) % shown.length; drawSlash(); return; }
      if (ev.key === 'Tab' || (ev.key === 'Enter' && !ev.shiftKey)) { ev.preventDefault(); run('slash.pick', { i: at }); return; }
      if (ev.key === 'Escape') { ev.stopPropagation(); hideSlash(); return; }
    }
    if (ev.key === 'Enter' && !ev.shiftKey) { ev.preventDefault(); run('chat.send'); }
    else if (ev.key === 'ArrowUp' && !box.value && lastSent) { ev.preventDefault(); box.value = lastSent; grow(); redraw('composer'); }
  });
}
