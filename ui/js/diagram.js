// Mermaid diagrams. One hidden, sandboxed frame draws them; the page only ever shows the
// result as an <img>, so nothing inside a diagram can run here.
import { put, $, $$ } from './ui.js';
import { html } from './util.js';

const D = { frame: null, ready: null, pending: new Map(), cache: new Map(), seq: 0 };
export const svgUrl = svg => 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(svg);

/** The theme as plain colours. Mermaid cannot read color-mix(), and hangs on empty ones. */
function theme() {
  const css = getComputedStyle(document.body);
  const ctx = (D.ctx ||= document.createElement('canvas').getContext('2d'));
  const v = (name, fallback) => { ctx.fillStyle = fallback; ctx.fillStyle = css.getPropertyValue(name).trim() || fallback; return ctx.fillStyle; };
  return { fg: v('--fg', '#e8e8e8'), bg: v('--bg', '#111111'), card: v('--card', '#1c1c1c'), primary: v('--primary', '#e3b75c'), muted: v('--muted', '#8a8a8a'), border: v('--border', '#333333'), font: 'Segoe UI, sans-serif' };
}

function worker() {
  return (D.ready ||= new Promise((resolve, reject) => {
    const f = document.createElement('iframe');
    f.setAttribute('sandbox', 'allow-scripts');
    f.className = 'diagram-worker';
    f.setAttribute('aria-hidden', 'true');
    f.tabIndex = -1;
    f.src = '/preview/mermaid';
    D.frame = f;
    const timer = setTimeout(() => reject(new Error('The diagram renderer did not load')), 20000);
    window.addEventListener('message', ev => {
      if (ev.source !== f.contentWindow || !ev.data?.oxideMermaid) return;
      const m = ev.data;
      if ('ready' in m) {
        clearTimeout(timer);
        if (m.ready) resolve(f); else reject(new Error(m.error));
        return;
      }
      const p = D.pending.get(m.id);
      if (!p) return;
      D.pending.delete(m.id);
      if (m.svg) p.resolve(m.svg); else p.reject(new Error(m.error || 'The diagram has an error'));
    });
    document.body.append(f);
  }));
}
function restart() {
  D.frame?.remove(); D.frame = null; D.ready = null;
  for (const p of D.pending.values()) p.reject(new Error('The diagram took too long'));
  D.pending.clear();
}

export async function diagramSvg(code) {
  const t = theme(), key = JSON.stringify(t) + code;
  if (D.cache.has(key)) return D.cache.get(key);
  let f;
  try { f = await worker(); } catch (e) { restart(); throw e; }
  const id = 'd' + (++D.seq);
  const svg = await new Promise((resolve, reject) => {
    D.pending.set(id, { resolve, reject });
    f.contentWindow.postMessage({ id, code, theme: t }, '*');
    // A render that never ends blocks every later one, so start over with a new frame.
    setTimeout(() => { if (D.pending.has(id)) restart(); }, 15000);
  });
  if (D.cache.size > 60) D.cache.clear();
  D.cache.set(key, svg);
  return svg;
}

/** Fills the diagram placeholders the Markdown renderer left under `root`. */
export function drawDiagrams(root) {
  $$('.mmd:not([data-done])', root).forEach(async el => {
    el.dataset.done = '1';
    const code = $('pre', el).textContent, target = $('.mmd-out', el);
    try { put(target, html`<img src="${svgUrl(await diagramSvg(code))}" alt="Diagram">`); }
    catch (e) { put(target, html`<p class="hint">${e.message}. Here is its source:</p><pre>${code}</pre>`); }
  });
}
export function redrawDiagrams() {
  $$('.mmd[data-done]').forEach(el => delete el.dataset.done);
  drawDiagrams(document);
}
