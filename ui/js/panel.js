// The side panel. Each tab owns its content: it is built when the tab opens and told about
// changes after that, so terminals, previews and half-typed forms survive redraws.
import { api } from './api.js';
import { html, baseName, slashes, samePath, plural } from './util.js';
import { highlight } from './markdown.js';
import { raw } from './util.js';
import { $, put, on, toast, confirmBox } from './ui.js';
import { icon } from './icons.js';
import { S, prefs, setPref, view, redraw, active, current, chatDir, AGENTS, upsertChat } from './state.js';
import { drawSideChat } from './chat.js';

const tabs = {};
const ORDER = ['changes', 'files', 'preview', 'terminal', 'browser', 'plan', 'side'];
export const registerTab = (id, tab) => { tabs[id] = tab; };
let mounted = null;
export const bodyOf = id => (mounted === id ? $('#panel-body') : null);

export function showPanel(tab) {
  setPref({ panel: true, panelTab: tab || prefs.panelTab });
  if (S.view === 'settings') { S.view = 'chat'; redraw('chat', 'sidebar'); }
  layoutPanel(); drawPanel();
  redraw('header');
}
export function hidePanel() { setPref({ panel: false }); redraw('panel', 'header'); }

function layoutPanel() {
  const open = prefs.panel && S.view !== 'settings';
  document.body.classList.toggle('panel-open', open);
  document.body.style.setProperty('--panel-w', prefs.panelW + 'px');
  return open;
}

export function drawPanel() {
  if (!layoutPanel()) { if (mounted) { tabs[mounted].unmount?.(); mounted = null; put($('#panel-body'), ''); } return; }
  const id = tabs[prefs.panelTab] ? prefs.panelTab : 'changes';
  put($('#panel-tabs'), html`${ORDER.filter(t => tabs[t] && (t !== 'side' || S.sideId)).map(t => html`<button role="tab" aria-selected="${String(!!(t === id))}" data-act="panel.tab" data-tab="${t}" title="${tabs[t].label}">${icon(tabs[t].icon)}<span>${tabs[t].label}</span></button>`)}<button class="panel-x" data-act="panel.toggle" title="Close panel (Ctrl+J)" aria-label="Close panel">${icon('panel')}</button>`);
  const body = $('#panel-body');
  if (mounted !== id) {
    if (mounted) tabs[mounted].unmount?.();
    body.replaceChildren(); delete body.dataset.chat;
    mounted = id;
    body.className = 'panel-body tab-' + id;
    tabs[id].mount(body);
  } else tabs[id].update?.(body);
}
view('panel', drawPanel);

/* ---------- Changes ---------- */
const G = { dir: null, data: null, busy: false };
export async function loadChanges() {
  const c = current(), dir = chatDir(c);
  G.dir = dir;
  if (!dir) { G.data = null; drawChanges(); return; }
  G.busy = true;
  if (!G.data) drawChanges();
  try {
    const d = await api('/git/diff?path=' + encodeURIComponent(dir));
    if (G.dir === dir) G.data = d;
  } finally { G.busy = false; }
  drawChanges();
  redraw('composer');
}
/** How many files changed in the open chat's folder, once known. */
export const changeCount = () => (G.data?.is_git && samePath(G.dir, chatDir(current())) ? G.data.changed_files.length : 0);

function drawChanges() {
  const host = bodyOf('changes');
  if (!host) return;
  const c = active(), d = G.data;
  if (!G.dir) { put(host, html`<div class="empty-panel">${icon('diff', 28)}<p>Pick a folder for this chat to see what changes in it.</p></div>`); return; }
  if (!d) { put(host, html`<p class="empty">Loading…</p>`); return; }
  if (!d.is_git) { put(host, html`<div class="empty-panel">${icon('diff', 28)}<p>${baseName(G.dir)} is not a git folder, so changes are not tracked.</p><button class="btn" data-act="git.init">Start tracking with git</button></div>`); return; }
  const n = d.changed_files.length, wt = c?.worktree_path;
  const note = $('#commit-msg', host)?.value || '';
  put(host, html`
    <div class="toolbar"><strong>${n ? plural(n, 'changed file') : 'No changes'}</strong><span class="grow"></span><button class="btn sm quiet" data-act="git.refresh">${icon('retry', 14)}Refresh</button></div>
    ${wt ? html`<div class="card"><p>This chat works in its own copy of the folder. When you are happy with it, commit and merge it back.</p>
      <button class="btn" data-act="git.merge">Merge into ${baseName(c.repo_path)}</button></div>` : ''}
    ${n ? html`<ul class="changed">${d.changed_files.map(f => html`<li><i class="st st-${(f.status || '?').trim()[0] === '?' ? 'A' : (f.status || '?').trim()[0]}">${(f.status || '').trim() === '??' ? 'new' : { M: 'edited', A: 'new', D: 'deleted', R: 'renamed' }[(f.status || '').trim()[0]] || f.status}</i><button class="link" data-act="file.open" data-path="${f.full_path}">${f.rel_path}</button></li>`)}</ul>` : ''}
    ${n && c ? html`<div class="commit"><input id="commit-msg" placeholder="Describe the change" value="${note}" aria-label="Commit message"><button class="btn primary" data-act="git.commit">Commit</button></div>` : ''}
    ${(d.hunks || []).map((h, i) => html`<section class="hunk"><header><button class="link" data-act="file.open" data-path="${G.dir + '/' + h.file}">${h.file}</button><span class="grow"></span>
      <button class="btn sm" data-act="git.hunk" data-i="${i}" data-accept="1" title="Stage this change">Keep</button><button class="btn sm danger" data-act="git.hunk" data-i="${i}" title="Undo this change in the file">Undo</button></header>
      <pre>${raw(highlight(h.header + '\n' + (h.preview || h.patch), 'diff'))}</pre></section>`)}`);
}
registerTab('changes', {
  label: 'Changes', icon: 'diff',
  mount: () => { drawChanges(); loadChanges(); },
  update: () => { if (!samePath(G.dir || '', chatDir(current()))) { G.data = null; loadChanges(); } },
});

/* ---------- Files ---------- */
const F = { root: null, dir: null, parent: null, entries: [], open: null, text: '', cut: false };
async function listDir(dir) {
  const r = await api('/fs/list?path=' + encodeURIComponent(dir));
  Object.assign(F, { dir: r.dir, parent: r.parent, entries: r.entries, open: null });
  drawFiles();
}
async function readFile(path) {
  const r = await api('/fs/read?path=' + encodeURIComponent(path));
  Object.assign(F, { open: path, text: r.content, cut: r.truncated });
  drawFiles();
}
function drawFiles() {
  const host = bodyOf('files');
  if (!host) return;
  if (!F.dir) { put(host, html`<div class="empty-panel">${icon('folder', 28)}<p>Pick a folder for this chat to browse its files.</p></div>`); return; }
  if (F.open) {
    put(host, html`<div class="toolbar"><button class="btn sm quiet" data-act="files.back">${icon('back', 14)}Back</button><strong title="${F.open}">${baseName(F.open)}</strong><span class="grow"></span>
      <button class="btn sm" data-act="files.attach" data-path="${F.open}">${icon('attach', 14)}Attach</button></div>
      <pre class="plain">${raw(highlight(F.text, F.open.split('.').pop()))}</pre>${F.cut ? html`<p class="hint">Showing the first 128 KB.</p>` : ''}`);
    return;
  }
  put(host, html`<div class="toolbar"><strong title="${slashes(F.dir)}">${baseName(F.dir)}</strong><span class="grow"></span>
      <button class="btn sm quiet" data-act="folder.reveal" data-path="${F.dir}">${icon('external', 14)}Show in folder</button></div>
    <ul class="filelist">
      ${F.parent && !samePath(F.dir, F.root) ? html`<li><button data-act="files.dir" data-path="${F.parent}">${icon('back', 15)}<span>Up one folder</span></button></li>` : ''}
      ${F.entries.map(e => html`<li><button data-act="${e.is_dir ? 'files.dir' : 'file.open'}" data-path="${e.path}">${icon(e.is_dir ? 'folder' : 'file', 15)}<span>${e.name}</span>${e.is_dir ? '' : html`<small>${size(e.size_bytes)}</small>`}</button></li>`)}
    </ul>${F.entries.length ? '' : html`<p class="empty">This folder is empty.</p>`}`);
}
const size = n => (n < 1024 ? n + ' B' : n < 1048576 ? Math.round(n / 1024) + ' KB' : (n / 1048576).toFixed(1) + ' MB');
function syncFiles() {
  const root = chatDir(current());
  if (!root) { Object.assign(F, { root: null, dir: null }); drawFiles(); }
  else if (F.root !== root) { F.root = root; listDir(root).catch(e => toast(e.message, 'error')); }
}
registerTab('files', { label: 'Files', icon: 'folder', mount: () => { syncFiles(); drawFiles(); }, update: syncFiles });

/* ---------- Plan: split a goal over several agents ---------- */
function drawPlan(host) {
  const c = active();
  const tasks = c?.tasks || [];
  const key = JSON.stringify([c?.id, tasks, c?.status, S.planResult?.chat === c?.id && S.planResult]);
  if (host.dataset.key === key) return;
  const goal = $('#plan-goal', host)?.value || '';
  host.dataset.key = key;
  const agents = Object.entries(AGENTS).filter(([d, a]) => d !== 'mock' || prefs.simulator);
  const pick = (id, label, value) => html`<label class="field"><span>${label}</span><select id="${id}">${agents.map(([d, a]) => html`<option value="${d}" ${raw(d === value ? 'selected' : '')}>${a.name}</option>`)}</select></label>`;
  const r = S.planResult?.chat === c?.id ? S.planResult : null;
  put(host, html`
    ${tasks.length ? html`<section><h3>Progress</h3><ul class="tasks">${tasks.map(t => html`<li class="${t.status}"><i></i><span>${t.title}</span></li>`)}</ul></section>` : ''}
    <section><h3>Plan and delegate</h3><p class="hint">One agent splits a goal into parts. Workers do the parts at the same time, each in its own copy of the folder, and the results are merged. Needs a git folder.</p>
      <label class="field"><span>Goal</span><textarea id="plan-goal" rows="4" placeholder="What should be finished at the end?">${goal}</textarea></label>
      <div class="cols">${pick('plan-planner', 'Planner', c?.driver || 'auto')}${pick('plan-worker', 'Workers', c?.driver || 'auto')}
      <label class="field"><span>How many workers</span><input id="plan-n" type="number" min="1" max="6" value="3"></label></div>
      <button class="btn primary" data-act="plan.run">Start</button></section>
    ${r ? html`<section><h3>Result</h3><ul class="tasks">${r.tasks.map(t => html`<li class="${t.error ? 'failed' : t.merged ? 'done' : 'skipped'}"><i></i><span>${t.title}${t.error ? html`<small>${t.error}</small>` : t.merged ? '' : html`<small>Not merged</small>`}</span></li>`)}</ul>
      ${r.combined_diff ? html`<details><summary>Combined changes</summary><pre>${raw(highlight(r.combined_diff, 'diff'))}</pre></details>` : ''}</section>` : ''}`);
}
registerTab('plan', { label: 'Plan', icon: 'plan', mount: h => { delete h.dataset.key; drawPlan(h); }, update: drawPlan });

registerTab('side', { label: 'Side chat', icon: 'columns', mount: drawSideChat, update: drawSideChat });

on({
  'panel.toggle': () => (prefs.panel ? hidePanel() : showPanel()),
  'panel.tab': d => showPanel(d.tab),
  'git.refresh': () => loadChanges(),
  'git.init': async () => {
    const r = await api('/shell/run', { body: { cwd: G.dir, command: 'git init' } });
    if (r.exit_code) throw new Error(r.stderr || 'git could not start here');
    await loadChanges();
  },
  'git.commit': async () => {
    const message = $('#commit-msg').value.trim();
    if (!message) { $('#commit-msg').focus(); return; }
    const r = await api(`/sessions/${S.activeId}/commit`, { body: { message } });
    $('#commit-msg').value = '';
    toast(r.summary || 'Committed');
    await loadChanges();
  },
  'git.merge': async () => {
    const c = active();
    if (!await confirmBox({ title: `Merge into ${baseName(c.repo_path)}?`, text: 'The committed work of this chat is merged into the branch your folder is on.', ok: 'Merge' })) return;
    const r = await api(`/sessions/${c.id}/merge`, { method: 'POST' });
    if (r.session) upsertChat(r.session);
    toast(r.summary || 'Merged');
    await loadChanges();
    redraw();
  },
  'git.hunk': async d => {
    await api('/git/hunk', { body: { path: G.dir, patch: G.data.hunks[Number(d.i)].patch, accept: !!d.accept } });
    toast(d.accept ? 'Kept (staged)' : 'Undone');
    await loadChanges();
  },
  'files.dir': d => listDir(d.path),
  'files.back': () => { F.open = null; drawFiles(); },
  'files.attach': d => { if (!S.attachments.includes(d.path)) S.attachments.push(d.path); redraw('composer'); },
  'file.open': async d => {
    const { previewKind } = await import('./util.js');
    if (previewKind(d.path) && active()) { const { openPreview } = await import('./preview.js'); await openPreview(d.path); return; }
    showPanel('files');
    await readFile(d.path);
  },
  'plan.run': async () => {
    const goal = $('#plan-goal').value.trim();
    if (!goal) { $('#plan-goal').focus(); return; }
    const { ensureChat } = await import('./composer.js');
    const body = { goal, worker_driver: $('#plan-worker').value, planner_driver: $('#plan-planner').value, max_workers: Number($('#plan-n').value) || 3 };
    const c = await ensureChat(goal);
    toast('Planning. Progress appears in the chat');
    const r = await api(`/sessions/${c.id}/plan-run`, { body });
    S.planResult = { chat: c.id, ...r };
    upsertChat(await api(`/sessions/${c.id}`));
    redraw();
  },
});
