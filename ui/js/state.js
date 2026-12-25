// All shared state, what it means, and which parts of the screen to redraw when it changes.
import { cleanPath, samePath } from './util.js';

export const AGENTS = {
  auto: { name: 'Auto', kind: 'auto', about: 'Picks an agent that has quota left' },
  claude_cli: { name: 'Claude Code', short: 'Claude', kind: 'cli', signIn: 'claude', install: 'npm install -g @anthropic-ai/claude-code' },
  codex_cli: { name: 'Codex', kind: 'cli', signIn: 'codex login', install: 'npm install -g @openai/codex' },
  gemini_cli: { name: 'Gemini CLI', short: 'Gemini', kind: 'cli', signIn: 'gemini', install: 'npm install -g @google/gemini-cli' },
  antigravity_cli: { name: 'Antigravity', kind: 'cli', signIn: 'agy' },
  open_code_cli: { name: 'OpenCode', kind: 'cli', signIn: 'opencode auth login', install: 'npm install -g opencode-ai' },
  groq_api: { name: 'Groq', kind: 'api' },
  open_ai_compatible: { name: 'OpenAI-compatible', kind: 'api' },
  local_server: { name: 'Local model', kind: 'local' },
  mock: { name: 'Simulator', kind: 'mock', about: 'Offline test agent' },
};
export const APPS = { claude_code: 'Claude Code', codex: 'Codex', antigravity: 'Antigravity', gemini_cli: 'Gemini CLI', opencode: 'OpenCode' };
export const PERMISSIONS = {
  ask: { name: 'Ask first', about: 'You approve commands, edits and clicks' },
  auto_edit: { name: 'Edit freely', about: 'File edits go ahead; commands still ask' },
  full_auto: { name: 'Full access', about: 'Nothing asks. Use it in folders you can lose' },
};
/** Agents that cannot stop and ask: what each mode means for them instead. */
const LOOK_ONLY = 'It can look around, but not change files';
const FIXED = {
  codex_cli: { ask: LOOK_ONLY, auto_edit: 'It can change files and run commands, in this folder only' },
  gemini_cli: { ask: LOOK_ONLY, auto_edit: 'File edits go ahead; other actions still need Oxide to ask you' },
  open_code_cli: { ask: LOOK_ONLY, auto_edit: 'File edits go ahead; commands still ask' },
  antigravity_cli: { ask: LOOK_ONLY, auto_edit: 'File edits go ahead; commands do not run' },
};
export const permissionAbout = (mode, driver) => FIXED[driver]?.[mode] || PERMISSIONS[mode].about;
export const agentName = d => AGENTS[d]?.name || String(d || '?');
export const appName = a => APPS[a] || a || 'Oxide';

const PREFS_KEY = 'oxide.prefs';
const DEFAULTS = {
  theme: 'temper', scheme: {}, backdrop: 'auto', motion: false, uiSize: 'normal', fontSize: 14,
  agent: 'auto', model: {}, permission: 'ask', isolate: true, folder: '',
  chime: true, notify: true, groupBy: 'date', collapsed: {}, onlyFolder: '',
  sidebar: true, sidebarW: 264, panel: false, panelW: 460, panelTab: 'changes', simulator: false,
};
function loadPrefs() {
  const read = k => { try { return JSON.parse(localStorage.getItem(k) || 'null'); } catch { return null; } };
  const saved = read(PREFS_KEY);
  if (saved) return { ...DEFAULTS, ...saved };
  // First run after the 0.1 interface: keep the choices that still mean something.
  const old = read('oxide_prefs');
  if (!old) return { ...DEFAULTS };
  return {
    ...DEFAULTS,
    ...(old.theme && old.theme !== 'swiss_dark' ? { theme: old.theme, scheme: old.schemes || {} } : {}),
    uiSize: old.uiSize || 'normal', permission: old.defaultAutonomy || 'ask', isolate: old.autoWorktree ?? true,
    chime: old.chime ?? true, notify: old.osNotify ?? true,
    groupBy: ['app', 'project', 'custom'].includes(old.groupBy) ? old.groupBy : 'date',
  };
}
export const prefs = loadPrefs();
export function setPref(patch) {
  Object.assign(prefs, patch);
  try { localStorage.setItem(PREFS_KEY, JSON.stringify(prefs)); } catch { /* private window: keep it for this run */ }
}

export const S = {
  online: false, version: '',
  chats: [], activeId: null, sideId: null,
  /** Settings of the chat being composed; it is only created when the first message is sent. */
  draft: null,
  stream: {}, thinking: {}, startedAt: {},
  view: 'chat', settingsTab: 'general',
  archived: false, search: '', hits: {},
  editing: null, attachments: [],
  workspaces: [], quotas: [], models: {}, providers: null, mcps: [], memory: [], voice: null, voiceStatus: null,
  extensions: null, ports: [], schedules: [], autostart: null, peer: null,
  assistants: [], links: {}, signIn: {}, prompts: [],
  pc: { armed: false, lock: null, windows: [] },
};

export const isBusy = c => c?.status === 'thinking' || c?.status === 'running';
export const chatById = id => S.chats.find(c => c.id === id) || null;
export const active = () => chatById(S.activeId);
/** What the composer edits: the open chat, or the draft of a new one. */
export const current = () => active() || S.draft;
export const chatDir = c => cleanPath(c?.worktree_path || c?.repo_path || '');
export const assistantOf = c => {
  const id = c?.id ? S.links[c.id] : c?.assistant;
  return id ? S.assistants.find(a => a.id === id) || null : null;
};
export const quotaOf = d => S.quotas.find(q => q.driver === d);
export const chatTitle = c => (/^New Chat \([0-9a-f]{6}\)$/.test(c?.name || '') ? 'New chat' : c?.name || 'New chat');

export function newDraft(patch = {}) {
  S.draft = {
    repo_path: prefs.folder || '', driver: prefs.agent, model: prefs.model[prefs.agent] || null,
    autonomy: prefs.permission, isolate: prefs.isolate, assistant: null, run_on: null, timeline: [], ...patch,
  };
  if (S.draft.driver === 'mock' && !prefs.simulator) S.draft.driver = 'auto';
  S.activeId = null;
}

/** Puts a chat from the daemon into the list, keeping one copy of each. */
export function upsertChat(chat) {
  if (!chat?.id) return null;
  const i = S.chats.findIndex(c => c.id === chat.id);
  if (i >= 0) S.chats[i] = chat; else S.chats.unshift(chat);
  return chat;
}

/** Did the last turn end with an error the chat already shows? Then no second message is needed. */
export const failedInChat = c => { const e = c?.timeline?.at(-1); return e?.type === 'tool_call' && e.tool_name === 'driver_error'; };

/** Folders worth offering: saved ones first, then those of recent chats. */
export function knownFolders(max = 8) {
  const list = [];
  const add = p => { const c = cleanPath(p || ''); if (c && c !== '.' && !list.some(x => samePath(x, c))) list.push(c); };
  S.workspaces.forEach(w => add(w.path));
  [...S.chats].sort((a, b) => String(b.updated_at).localeCompare(String(a.updated_at)))
    .forEach(c => { if (!/[\\/]\.?oxide[\\/](work|chats)/i.test(c.repo_path)) add(c.repo_path); });
  return list.slice(0, max);
}

export const syncOn = () => !!S.peer && (S.peer.role === 'server' || S.peer.configured);
export const here = () => (S.peer?.role === 'server' ? 'server' : 'pc');
export const homeOf = x => x?.home || here();
export const machineUp = h => h === here() || (here() === 'server' ? !!S.peer?.pc_online : !!S.peer?.connected);

/* ---------- Redraw scheduling: many changes in one frame draw once ---------- */
const views = {};
const dirty = new Set();
export const view = (name, draw) => { views[name] = draw; };
export function redraw(...names) {
  if (!dirty.size) requestAnimationFrame(flush);
  (names.length ? names : Object.keys(views)).forEach(n => dirty.add(n));
}
function flush() {
  const names = [...dirty];
  dirty.clear();
  for (const n of names) {
    try { views[n]?.(); } catch (e) { console.error(`drawing "${n}" failed`, e); }
  }
}
