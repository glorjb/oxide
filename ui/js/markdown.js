// Markdown and syntax colours without dependencies. Input is untrusted agent output:
// text is escaped first and only the markup built here is ever added.
import { esc, raw } from './util.js';

const KEYWORDS = new Set(('as async await break case catch class const continue crate def default del do dyn elif else enum export extends ' +
  'false fn for from func function go if impl import in interface let loop match mod move mut new nil none null or package pass ' +
  'pub raise ref return self Self static struct super switch this throw trait true try type typeof undefined unsafe use var void ' +
  'where while with yield echo fi then esac done local readonly SELECT FROM WHERE INSERT UPDATE DELETE JOIN True False None').split(' '));
const HASH_LANG = /^(py|python|sh|bash|zsh|shell|ps1|powershell|toml|yaml|yml|rb|ruby|r|make|dockerfile)$/;
const RE_HASH = /(#[^\n]*)|("(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`)|\b(\d+(?:\.\d+)?)\b|\b([A-Za-z_]\w*)(?=\s*\()|\b([A-Za-z_]\w*)\b/g;
const RE_C = /(\/\/[^\n]*|\/\*[\s\S]*?\*\/|<!--[\s\S]*?-->)|("(?:\\.|[^"\\])*"|'(?:\\.|[^'\\\n])*'|`(?:\\.|[^`\\])*`)|\b(\d+(?:\.\d+)?)\b|\b([A-Za-z_]\w*)(?=\s*[(!])|\b([A-Za-z_]\w*)\b/g;

export function highlight(code, lang = '') {
  const l = lang.toLowerCase();
  if (l === 'diff') {
    return code.split('\n').map(line => {
      const c = /^\+(?!\+\+)/.test(line) ? 'd-add' : /^-(?!--)/.test(line) ? 'd-del' : line.startsWith('@@') ? 'd-at' : '';
      return c ? `<span class="${c}">${esc(line)}</span>` : esc(line);
    }).join('\n');
  }
  let result = '', last = 0;
  for (const m of code.matchAll(HASH_LANG.test(l) ? RE_HASH : RE_C)) {
    const [tok, comment, str, num, fn, word] = m;
    const cls = comment ? 'tk-c' : str ? 'tk-s' : num ? 'tk-n' : KEYWORDS.has(fn || word) ? 'tk-k' : fn ? 'tk-f' : '';
    result += esc(code.slice(last, m.index)) + (cls ? `<span class="${cls}">${esc(tok)}</span>` : esc(tok));
    last = m.index + tok.length;
  }
  return result + esc(code.slice(last));
}

function inline(text) {
  // Code spans are set aside so nothing inside them is formatted.
  const codes = [];
  return esc(text)
    .replace(/`([^`]+)`/g, (_, c) => { codes.push(c); return `\u0000${codes.length - 1}\u0000`; })
    .replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
    .replace(/~~([^~]+)~~/g, '<del>$1</del>')
    .replace(/(^|[\s(])\*([^*\s][^*]*)\*(?=[\s).,!?:;]|$)/g, '$1<em>$2</em>')
    .replace(/\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)/g, '<a href="$2" target="_blank" rel="noopener noreferrer">$1</a>')
    .replace(/(^|[\s(])(https?:\/\/[^\s<)]+[^\s<).,;:!?])/g, '$1<a href="$2" target="_blank" rel="noopener noreferrer">$2</a>')
    .replace(/\u0000(\d+)\u0000/g, (_, i) => `<code>${codes[i]}</code>`);
}

const cells = l => l.trim().replace(/^\|/, '').replace(/\|$/, '').split('|').map(c => c.trim());
const ITEM = /^(\s*)(?:([-*•])|(\d+)[.)])\s+(.*)$/;

/** Lines of one list (nested by indent) to markup. */
function list(items) {
  let result = '', i = 0;
  const base = items[0].indent;
  const ordered = items[0].num != null;
  while (i < items.length) {
    const it = items[i++];
    const kids = [];
    while (i < items.length && items[i].indent > base) kids.push(items[i++]);
    const task = /^\[([ xX])\]\s+(.*)$/.exec(it.text);
    const body = task ? `<span class="task${task[1] === ' ' ? '' : ' on'}"></span>${inline(task[2])}` : inline(it.text);
    result += `<li${task ? ' class="has-task"' : ''}>${body}${kids.length ? list(kids) : ''}</li>`;
  }
  const start = ordered && items[0].num !== 1 ? ` start="${items[0].num}"` : '';
  return ordered ? `<ol${start}>${result}</ol>` : `<ul>${result}</ul>`;
}

function blocks(text) {
  const lines = text.split('\n');
  let result = '', para = [], items = [];
  const flush = () => {
    if (para.length) { result += `<p>${para.map(inline).join('<br>')}</p>`; para = []; }
    if (items.length) { result += list(items); items = []; }
  };
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    let m;
    if (!line.trim()) {
      // A blank line between list items does not end the list.
      const next = lines.slice(i + 1).find(l => l.trim());
      if (!(items.length && next && ITEM.test(next))) flush();
      continue;
    }
    if (/^\s*\|.*\|\s*$/.test(line) && /^\s*\|?\s*:?-{2,}/.test(lines[i + 1] || '')) {
      flush();
      const head = cells(line), rows = [];
      for (i += 2; i < lines.length && /^\s*\|.*\|\s*$/.test(lines[i]); i++) rows.push(cells(lines[i]));
      i--;
      result += `<div class="tbl"><table><thead><tr>${head.map(c => `<th>${inline(c)}</th>`).join('')}</tr></thead><tbody>${
        rows.map(r => `<tr>${r.map(c => `<td>${inline(c)}</td>`).join('')}</tr>`).join('')}</tbody></table></div>`;
      continue;
    }
    if ((m = /^(#{1,6})\s+(.*?)\s*#*$/.exec(line))) { flush(); const n = Math.min(m[1].length, 4); result += `<h${n}>${inline(m[2])}</h${n}>`; continue; }
    if (/^\s*([-*_])(\s*\1){2,}\s*$/.test(line)) { flush(); result += '<hr>'; continue; }
    if ((m = ITEM.exec(line))) {
      if (para.length) flush();
      const num = m[3] == null ? null : Number(m[3]);
      if (items.length && m[1].length <= items[0].indent && (items[0].num == null) !== (num == null)) flush();
      items.push({ indent: m[1].replace(/\t/g, '    ').length, num, text: m[4] });
      continue;
    }
    if (items.length && /^\s{2,}\S/.test(line)) { items[items.length - 1].text += ' ' + line.trim(); continue; }
    if (/^>\s?/.test(line)) {
      flush();
      const quote = [];
      for (; i < lines.length && /^>\s?/.test(lines[i]); i++) quote.push(lines[i].replace(/^>\s?/, ''));
      i--;
      result += `<blockquote>${blocks(quote.join('\n'))}</blockquote>`;
      continue;
    }
    if (items.length) flush();
    para.push(line);
  }
  flush();
  return result;
}

const SHELL = /^(sh|bash|zsh|shell|console|powershell|pwsh|ps1?|cmd|bat)$/i;

function codeBlock(lang, code, closed) {
  if (/^mermaid$/i.test(lang) && closed) {
    return `<figure class="mmd"><pre hidden>${esc(code)}</pre><div class="mmd-out"></div><figcaption><button class="btn sm quiet" data-act="diagram.open">Open large</button><button class="btn sm quiet" data-act="code.copy">Copy source</button></figcaption></figure>`;
  }
  return `<div class="code"><div class="code-bar"><span>${esc(lang || 'text')}</span>${
    SHELL.test(lang) ? '<button class="btn sm quiet" data-act="code.term" title="Paste into the terminal. You press Enter.">Paste in terminal</button>' : ''
  }<button class="btn sm quiet" data-act="code.copy">Copy</button></div><pre><code>${highlight(code, lang)}</code></pre></div>`;
}

/** Markdown to safe markup. An unclosed fence (still streaming) runs to the end. */
export function markdown(source) {
  const src = String(source ?? '').replace(/\r\n/g, '\n').replace(/\u0000/g, '');
  let result = '', last = 0;
  const fence = /(^|\n)[ \t]*(```+|~~~+)([\w+#.-]*)[^\n]*\n([\s\S]*?)(?:\n[ \t]*\2[ \t]*(?=\n|$)|$)/g;
  for (const m of src.matchAll(fence)) {
    result += blocks(src.slice(last, m.index));
    const closed = m[0].trimEnd().endsWith(m[2]) && m[0].trim().length > m[2].length * 2;
    result += codeBlock(m[3], m[4].replace(/\n$/, ''), closed);
    last = m.index + m[0].length;
  }
  return raw(result + blocks(src.slice(last)));
}
