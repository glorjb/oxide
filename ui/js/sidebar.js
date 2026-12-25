// The chat list: search, grouping, per-chat menu, and the usage summary under it.
import { api } from './api.js';
import { html, baseName, cleanPath, countdown, groupOf, relTime, samePath, tightestWindow, plural } from './util.js';
import { $, put, on, menu, toast, confirmBox, promptBox } from './ui.js';
import { icon } from './icons.js';
import { S, prefs, setPref, view, redraw, chatById, chatTitle, isBusy, appName, agentName, newDraft, upsertChat, assistantOf, syncOn, homeOf, knownFolders } from './state.js';

const GROUPS = [['date', 'By date'], ['project', 'By folder'], ['app', 'By app'], ['custom', 'By group']];

function visibleChats() {
  const q = S.search.trim().toLowerCase();
  return S.chats.filter(c => {
    if (!!c.archived !== S.archived) return false;
    if (prefs.onlyFolder && !samePath(c.repo_path, prefs.onlyFolder)) return false;
    if (!q || S.hits[c.id] !== undefined) return true;
    const hay = [c.name, agentName(c.driver), c.model, cleanPath(c.repo_path), c.group, c.source && appName(c.source.app)].join(' ').toLowerCase();
    return q.split(/\s+/).every(t => hay.includes(t));
  }).sort((a, b) => String(b.updated_at).localeCompare(String(a.updated_at)));
}

export function homeBadge(c) {
  if (!syncOn()) return '';
  const h = homeOf(c), n = S.peer?.queued?.[c.id] || 0;
  if (h === 'pc' && n) return html`<span class="tag warn" title="Waiting for the PC to come online">${plural(n, 'message')} waiting</span>`;
  return html`<span class="where" title="Runs on the ${h === 'pc' ? 'PC' : 'server'}">${icon(h === 'pc' ? 'pc' : 'server', 13)}</span>`;
}

const STATUS = { needs_approval: ['needs', 'Needs your approval'], thinking: ['busy', 'Working'], running: ['busy', 'Working'], error: ['error', 'Stopped with an error'] };

function row(c) {
  const [cls, label] = STATUS[c.status] || (c.unread ? ['unread', 'New reply'] : ['', '']);
  const hit = S.search.trim() && S.hits[c.id];
  return html`<div class="chat-row ${c.id === S.activeId && S.view === 'chat' ? 'on' : ''} ${cls}">
    <button class="chat-open" data-act="chat.open" data-id="${c.id}" title="${chatTitle(c)}">
      <span class="chat-name">${cls ? html`<i class="dot ${cls}" title="${label}"></i>` : ''}<span>${chatTitle(c)}</span></span>
      <span class="chat-sub">${hit ? html`<span class="hit">${hit}</span>` : html`<span>${assistantOf(c)?.name || agentName(c.driver)}</span>`}${homeBadge(c)}<time>${relTime(c.updated_at)}</time></span>
    </button>
    <button class="icon-btn chat-more" data-act="chat.menu" data-id="${c.id}" aria-label="Options for ${chatTitle(c)}" aria-haspopup="menu">${icon('more')}</button>
  </div>`;
}

function drawList() {
  const list = visibleChats(), pinned = list.filter(c => c.pinned), rest = list.filter(c => !c.pinned);
  const groups = new Map();
  for (const c of rest) {
    const g = groupOf(c, prefs.groupBy, appName);
    if (!groups.has(g.key)) groups.set(g.key, { ...g, items: [] });
    groups.get(g.key).items.push(c);
  }
  const ordered = [...groups.values()].sort((a, b) => a.rank - b.rank || String(b.items[0].updated_at).localeCompare(String(a.items[0].updated_at)));
  const section = (key, label, items, title = '') => {
    const id = prefs.groupBy + ':' + key, closed = !S.search && prefs.collapsed[id];
    return html`<section class="group"><button class="group-head" data-act="group.fold" data-id="${id}" aria-expanded="${String(!!(!closed))}" title="${title}">
      <span>${label}</span><small>${items.length}</small></button>${closed ? '' : items.map(row)}</section>`;
  };
  const filters = [S.archived && 'Archived chats', prefs.onlyFolder && baseName(prefs.onlyFolder)].filter(Boolean);
  put($('#chat-list'), html`
    ${filters.length ? html`<div class="filter-note"><span>${filters.join(' in ')}</span><button class="btn sm quiet" data-act="list.clear">Show all</button></div>` : ''}
    ${pinned.length ? section('pinned', 'Pinned', pinned) : ''}
    ${ordered.map(g => section(g.key, g.label, g.items, g.title))}
    ${list.length ? '' : html`<p class="empty">${S.search ? `Nothing matches “${S.search}”.` : S.archived ? 'No archived chats.' : 'Your chats will appear here.'}</p>`}`);
}

/** One slim bar per subscription, showing what is left of the tightest limit. */
export function meter(w) {
  const p = w?.percent_remaining;
  const cls = p == null ? 'unknown' : p > 50 ? '' : p > 20 ? 'low' : 'out';
  return html`<span class="meter ${cls}" title="${p == null ? 'Amount left is not known' : Math.round(p) + '% left'}"><i style="width:${p == null ? 0 : Math.max(3, p)}%"></i></span>`;
}
function drawUsage() {
  const subs = S.quotas.filter(q => q.connected && q.windows?.length && ['claude_cli', 'codex_cli', 'gemini_cli'].includes(q.driver));
  put($('#usage'), subs.length ? html`<button class="usage" data-act="settings.open" data-tab="usage" title="Usage and limits">${subs.map(q => {
    const w = tightestWindow(q);
    const name = q.driver === 'claude_cli' ? 'Claude' : q.driver === 'codex_cli' ? 'Codex' : 'Gemini';
    if (w?.percent_remaining == null) return html`<span>${name}</span><span class="num wide">${w?.resets_at ? `resets in ${countdown(w.resets_at)}` : 'not known yet'}</span>`;
    return html`<span>${name}</span>${meter(w)}<span class="num">${Math.round(w.percent_remaining)}%</span>`;
  })}</button>` : '');
}

view('sidebar', () => { drawList(); drawUsage(); });

/* ---------- Actions on chats ---------- */
export async function openChat(id) {
  const c = chatById(id);
  if (!c) return;
  S.activeId = id; S.view = 'chat'; S.editing = null; c.unread = false;
  if (S.sideId === id) S.sideId = null;
  redraw();
  await loadTimeline(c);
}
/** Imported chats arrive without their messages; fetch them the first time one opens. */
export async function loadTimeline(c) {
  if (!c?.timeline_lazy || c.loading) return;
  c.loading = true;
  try { upsertChat(await api(`/sessions/${c.id}`)); } finally { c.loading = false; }
  redraw('chat', 'panel');
}

export function newChat(patch) {
  newDraft(patch);
  S.view = 'chat'; S.archived = false;
  redraw();
  requestAnimationFrame(() => $('#prompt')?.focus());
}

let timer = null;
on({
  'chat.new': () => newChat(),
  'chat.open': d => openChat(d.id),
  'chat.menu': (d, el) => {
    const c = chatById(d.id);
    if (!c) return;
    const data = { id: c.id };
    menu(el, [
      { label: 'Rename', icon: 'edit', act: 'chat.rename', data },
      { label: c.pinned ? 'Unpin' : 'Pin', icon: 'pin', act: 'chat.pin', data },
      { label: 'Move to group', icon: 'tag', act: 'chat.group', data },
      c.id !== S.activeId && S.activeId && { label: 'Open beside this chat', icon: 'columns', act: 'side.open', data },
      { label: 'Export as Markdown', icon: 'export', act: 'chat.export', data },
      c.timeline?.length ? { label: 'Save as assistant', icon: 'star', act: 'assistant.fromChat', data } : null,
      syncOn() && { label: homeOf(c) === 'pc' ? 'Continue on the server' : 'Continue on this PC', icon: homeOf(c) === 'pc' ? 'server' : 'pc', act: 'chat.move', data: { ...data, to: homeOf(c) === 'pc' ? 'server' : 'pc' } },
      '-',
      { label: c.archived ? 'Restore from archive' : 'Archive', icon: 'archive', act: 'chat.archive', data },
      { label: 'Delete', icon: 'trash', danger: true, act: 'chat.delete', data },
    ], { align: 'end' });
  },
  'chat.rename': async d => {
    const c = chatById(d.id);
    const name = await promptBox({ title: 'Rename chat', label: 'Name', value: chatTitle(c), ok: 'Rename' });
    if (!name) return;
    upsertChat(await api(`/sessions/${c.id}/rename`, { body: { name } }));
    redraw('sidebar', 'chat');
  },
  'chat.pin': async d => { upsertChat(await api(`/sessions/${d.id}/pin`, { method: 'POST' })); redraw('sidebar'); },
  'chat.group': async d => {
    const c = chatById(d.id);
    const options = [...new Set(S.chats.map(x => (x.group || '').trim()).filter(Boolean))].sort();
    const group = await promptBox({ title: 'Move to group', label: 'Group name (leave empty for none)', value: c.group || '', ok: 'Move', options });
    if (group === null) return;
    upsertChat({ ...c, ...await api(`/sessions/${c.id}/group`, { body: { group: group || null } }) });
    if (group) setPref({ groupBy: 'custom' });
    redraw('sidebar');
  },
  'chat.export': async d => {
    const r = await api(`/sessions/${d.id}/report`);
    const a = document.createElement('a');
    a.href = URL.createObjectURL(new Blob([r.markdown], { type: 'text/markdown' }));
    a.download = chatTitle(chatById(d.id)).replace(/[\\/:*?"<>|]+/g, ' ').slice(0, 80) + '.md';
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 10000);
    toast('Exported to your downloads folder');
  },
  'chat.move': async d => {
    upsertChat(await api(`/sessions/${d.id}/home`, { body: { to: d.to } }));
    toast(d.to === 'pc' ? 'This chat now runs on this PC' : 'This chat now runs on the server');
    redraw('sidebar', 'chat');
  },
  'chat.archive': async d => {
    const c = upsertChat(await api(`/sessions/${d.id}/archive`, { method: 'POST' }));
    if (c.archived && S.activeId === c.id) newDraft();
    toast(c.archived ? 'Archived' : 'Restored', 'info', { label: 'Undo', run: () => api(`/sessions/${c.id}/archive`, { method: 'POST' }).then(x => { upsertChat(x); redraw('sidebar'); }) });
    redraw();
  },
  'chat.delete': async d => {
    const c = chatById(d.id);
    const extra = c.worktree_path ? ' Its separate working copy is removed too, including changes you have not merged.' : ' Files in its folder are not touched.';
    if (!await confirmBox({ title: 'Delete this chat?', text: `“${chatTitle(c)}” and its messages are removed for good.${extra}`, ok: 'Delete', danger: true })) return;
    await api(`/sessions/${c.id}`, { method: 'DELETE' });
    forget(c.id);
    toast('Deleted');
  },
  'group.fold': d => {
    const collapsed = { ...prefs.collapsed };
    if (collapsed[d.id]) delete collapsed[d.id]; else collapsed[d.id] = true;
    setPref({ collapsed }); redraw('sidebar');
  },
  'list.menu': (d, el) => menu(el, [
    { title: 'Arrange chats' },
    ...GROUPS.map(([k, label]) => ({ label, on: prefs.groupBy === k, act: 'list.group', data: { by: k } })),
    '-',
    { label: S.archived ? 'Back to current chats' : 'Archived chats', icon: 'archive', act: 'list.archived' },
    ...(knownFolders().length > 1 ? ['-', { title: 'Only chats in' }, { label: 'Any folder', on: !prefs.onlyFolder, act: 'list.folder', data: { path: '' } },
      ...knownFolders(6).map(p => ({ label: baseName(p), on: samePath(prefs.onlyFolder, p), act: 'list.folder', data: { path: p } }))] : []),
    '-',
    { label: 'Import chats from other apps', icon: 'import', act: 'import.open' },
  ], { align: 'end' }),
  'list.group': d => { setPref({ groupBy: d.by }); redraw('sidebar'); },
  'list.archived': () => { S.archived = !S.archived; redraw('sidebar'); },
  'list.folder': d => { setPref({ onlyFolder: d.path }); redraw('sidebar'); },
  'list.clear': () => { S.archived = false; setPref({ onlyFolder: '' }); redraw('sidebar'); },
  'list.search': (d, el) => {
    S.search = el.value; S.hits = {};
    redraw('sidebar');
    clearTimeout(timer);
    const q = S.search.trim();
    if (!q) return;
    timer = setTimeout(async () => {
      const hits = await api(`/sessions/search?limit=60&q=${encodeURIComponent(q)}`).catch(() => []);
      if (S.search.trim() !== q) return;
      S.hits = Object.fromEntries(hits.map(h => [h.session_id, (h.snippet || '').replace(/[[\]]/g, '')]));
      redraw('sidebar');
    }, 160);
  },
});

/** Drops a chat that no longer exists, wherever it was deleted. */
export function forget(id) {
  S.chats = S.chats.filter(c => c.id !== id);
  if (S.sideId === id) S.sideId = null;
  if (S.activeId === id) newDraft();
  redraw();
}
