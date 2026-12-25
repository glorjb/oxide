// Pure helpers. Nothing here touches the DOM or the network, so all of it is unit-tested.

export const esc = s => String(s ?? '')
  .replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;').replace(/'/g, '&#39;');

/** Markup that is already safe. Everything else put into `html` is escaped. */
export class Raw {
  constructor(s) { this.s = s; }
  toString() { return this.s; }
}
export const raw = s => new Raw(String(s ?? ''));

const out = v =>
  v instanceof Raw ? v.s
    : Array.isArray(v) ? v.map(out).join('')
      : v == null || v === false || v === true ? ''
        : esc(v);

/** html`<b>${untrusted}</b>` escapes every value unless it came from `html` or `raw`. */
export const html = (strings, ...values) =>
  new Raw(strings.reduce((acc, s, i) => acc + s + (i < values.length ? out(values[i]) : ''), ''));

/** Windows canonical paths come back as \\?\C:\...; show them the normal way. */
export function cleanPath(p) {
  const s = String(p ?? '');
  if (s.startsWith('\\\\?\\UNC\\')) return '\\\\' + s.slice(8);
  return s.startsWith('\\\\?\\') ? s.slice(4) : s;
}
export const slashes = p => cleanPath(p).replace(/\\/g, '/');
export const baseName = p => slashes(p).split('/').filter(Boolean).pop() || String(p ?? '');
export const samePath = (a, b) => {
  const n = p => slashes(p).replace(/\/+$/, '').toLowerCase();
  return n(a) === n(b);
};

/** A path from a reply or the file list, made relative to `root`; null when it lies outside. */
export function relativeTo(root, path) {
  const p = slashes(path).trim().replace(/^["'`(]+|["'`),.:;]+$/g, '');
  if (/^[A-Za-z]:\//.test(p) || p.startsWith('/')) {
    const r = slashes(root).replace(/\/$/, '');
    return p.toLowerCase().startsWith(r.toLowerCase() + '/') ? p.slice(r.length + 1) : null;
  }
  const rel = p.replace(/^\.\//, '');
  return rel.split('/').includes('..') ? null : rel;
}

export function relTime(iso, now = Date.now()) {
  const d = (now - new Date(iso).getTime()) / 1000;
  if (!isFinite(d)) return '';
  if (d < 60) return 'now';
  if (d < 3600) return Math.floor(d / 60) + 'm';
  if (d < 86400) return Math.floor(d / 3600) + 'h';
  return Math.floor(d / 86400) + 'd';
}

export function countdown(iso, now = Date.now()) {
  if (!iso) return '';
  let s = Math.max(0, Math.floor((new Date(iso).getTime() - now) / 1000));
  const d = Math.floor(s / 86400); s %= 86400;
  const h = Math.floor(s / 3600); s %= 3600;
  const m = Math.floor(s / 60);
  if (d) return `${d}d ${h}h`;
  if (h) return `${h}h ${m}m`;
  return m ? `${m}m` : `${s % 60}s`;
}

export function duration(ms) {
  const s = ms / 1000;
  if (s < 10) return s.toFixed(1) + 's';
  if (s < 60) return Math.round(s) + 's';
  return `${Math.floor(s / 60)}m ${Math.round(s % 60)}s`;
}

export const plural = (n, one, many = one + 's') => `${n} ${n === 1 ? one : many}`;

/** Sidebar heading for a chat, for the chosen grouping. `rank` orders the headings. */
export function groupOf(chat, mode, appLabel = a => a, now = new Date()) {
  if (mode === 'app') {
    return chat.source ? { key: chat.source.app, label: appLabel(chat.source.app), rank: 1 } : { key: 'oxide', label: 'Oxide', rank: 0 };
  }
  if (mode === 'project') {
    const dir = cleanPath(chat.source?.project_dir || chat.repo_path || '');
    return !dir || dir === '.' ? { key: '', label: 'No folder', rank: 1 } : { key: slashes(dir).toLowerCase(), label: baseName(dir), title: dir, rank: 0 };
  }
  if (mode === 'custom') {
    const g = (chat.group || '').trim();
    return g ? { key: g.toLowerCase(), label: g, rank: 0 } : { key: '', label: 'No group', rank: 1 };
  }
  const day = x => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const diff = Math.round((day(now) - day(new Date(chat.updated_at))) / 86400000);
  if (diff <= 0) return { key: 'today', label: 'Today', rank: 0 };
  if (diff === 1) return { key: 'yesterday', label: 'Yesterday', rank: 1 };
  if (diff < 7) return { key: 'week', label: 'This week', rank: 2 };
  return { key: 'earlier', label: 'Earlier', rank: 3 };
}

/** The line of a long error that says what went wrong. */
export function errorSummary(text) {
  const lines = String(text || '').split(/\r?\n/).map(l => l.trim()).filter(Boolean);
  const hit = [...lines].reverse().find(l => /\b(error|failed|fatal|denied|not found|unauthorized|quota|rate.?limit)\b/i.test(l) && !/^warning/i.test(l));
  const pick = hit || lines[0] || 'Unknown error';
  return pick.length > 180 ? pick.slice(0, 177) + '…' : pick;
}

/** RFC 4180 CSV, with the delimiter guessed from the first line. */
export function parseCsv(text, delim, max = 2000) {
  const first = text.split('\n', 1)[0];
  const count = c => first.split(c).length;
  const d = delim || (count(';') > count(',') ? ';' : ',');
  const rows = [];
  let row = [], cell = '', quoted = false;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (quoted) {
      if (c !== '"') cell += c;
      else if (text[i + 1] === '"') { cell += '"'; i++; }
      else quoted = false;
    } else if (c === '"') quoted = true;
    else if (c === d) { row.push(cell); cell = ''; }
    else if (c === '\n' || c === '\r') {
      if (c === '\r' && text[i + 1] === '\n') i++;
      row.push(cell); rows.push(row); row = []; cell = '';
      if (rows.length > max) return rows;
    } else cell += c;
  }
  if (cell || row.length) { row.push(cell); rows.push(row); }
  return rows;
}

const KINDS = {
  html: ['html', 'htm'],
  image: ['svg', 'png', 'jpg', 'jpeg', 'gif', 'webp', 'avif', 'bmp', 'ico'],
  pdf: ['pdf'],
  md: ['md', 'markdown'],
  csv: ['csv', 'tsv'],
  office: ['docx', 'doc', 'pptx', 'ppt', 'xlsx', 'xls', 'odt', 'odp', 'ods', 'rtf'],
};
/** How a file is previewed, or null for plain text. */
export function previewKind(path) {
  const ext = String(path).split(/[?#]/)[0].split('.').pop().toLowerCase();
  return Object.keys(KINDS).find(k => KINDS[k].includes(ext)) || null;
}

const FILE_RE = /(?:[A-Za-z]:[\\/]|\.{1,2}[\\/]|[\\/])?(?:[\w.\- ]*[\w-][\\/])*[\w.\-]+\.(?:html?|svg|png|jpe?g|gif|webp|pdf|docx?|pptx?|xlsx?|csv|tsv|md|odt|odp|ods)\b/gi;
/** Previewable files mentioned in a reply. Skips URLs and email-like text. */
export function filePathsIn(text, max = 8) {
  const src = String(text || ''), found = new Set();
  for (const m of src.matchAll(FILE_RE)) {
    const before = src.slice(Math.max(0, m.index - 3), m.index);
    if (/:\/\/?$|\w$|@$/.test(before) && !/^[A-Za-z]:/.test(m[0])) continue;
    found.add(m[0].trim());
    if (found.size >= max) break;
  }
  return [...found];
}

/** Splits `/name args`; null when the text isn't a command. */
export function parseSlash(text) {
  const m = /^\/([\w-]+)(?:\s+([\s\S]*))?$/.exec(text);
  return m ? { name: m[1].toLowerCase(), args: (m[2] || '').trim() } : null;
}
export function fillPrompt(body, args) {
  if (body.includes('$ARGUMENTS')) return body.split('$ARGUMENTS').join(args);
  return args ? body + '\n\n' + args : body;
}

/** 16-bit mono WAV at 16 kHz (what whisper.cpp reads) from float samples. */
export function encodeWav(samples, fromRate, toRate = 16000) {
  const n = Math.floor(samples.length * toRate / fromRate);
  const view = new DataView(new ArrayBuffer(44 + n * 2));
  const str = (o, s) => [...s].forEach((c, i) => view.setUint8(o + i, c.charCodeAt(0)));
  str(0, 'RIFF'); view.setUint32(4, 36 + n * 2, true); str(8, 'WAVEfmt ');
  view.setUint32(16, 16, true); view.setUint16(20, 1, true); view.setUint16(22, 1, true);
  view.setUint32(24, toRate, true); view.setUint32(28, toRate * 2, true);
  view.setUint16(32, 2, true); view.setUint16(34, 16, true); str(36, 'data'); view.setUint32(40, n * 2, true);
  for (let i = 0; i < n; i++) {
    const s = Math.max(-1, Math.min(1, samples[Math.floor(i * fromRate / toRate)] || 0));
    view.setInt16(44 + i * 2, s < 0 ? s * 0x8000 : s * 0x7fff, true);
  }
  return view.buffer;
}

/** The limit that runs out first: lowest known %, else the soonest reset. */
export function tightestWindow(quota) {
  const ws = quota?.windows || [];
  return ws.filter(w => w.percent_remaining != null).sort((a, b) => a.percent_remaining - b.percent_remaining)[0]
    || ws.filter(w => w.resets_at).sort((a, b) => new Date(a.resets_at) - new Date(b.resets_at))[0]
    || ws[0] || null;
}

/** A chat's name: the start of its first message, cut at a word. */
export function titleFrom(text, max = 48) {
  const line = String(text || '').split('\n').map(l => l.trim()).find(Boolean) || '';
  const t = line.replace(/^[#\-*/ ]+/, '').replace(/[.:, ]+$/, '');
  if (t.length <= max) return t || 'New chat';
  const cut = t.lastIndexOf(' ', max);
  return t.slice(0, cut > max / 2 ? cut : max).trimEnd() + '…';
}
