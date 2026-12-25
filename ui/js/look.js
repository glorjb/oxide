// Applies theme, sizes and the optional backdrop.
import { $ } from './ui.js';
import { S, prefs } from './state.js';
import { THEMES, externalTheme, luminance } from './themes.js';
import { recolourTerminals } from './terminal.js';
import { redrawDiagrams } from './diagram.js';

export const allThemes = () => ({ ...THEMES, ...Object.fromEntries((S.extensions?.themes || []).filter(t => t.schemes?.length).map(t => ['ext:' + t.id, externalTheme(t)])) });
export const BACKDROPS = [['auto', 'Matches the theme'], ['none', 'None'], ['dots', 'Dots'], ['dither', 'Dither'], ['ascii', 'Characters'], ['grid', 'Grid'], ['waves', 'Contour lines'], ['scope', 'Oscilloscope'], ['stars', 'Stars']];
export const native = msg => window.ipc?.postMessage(msg);

let kind = 'none';
export function applyLook() {
  const themes = allThemes(), id = themes[prefs.theme] ? prefs.theme : 'temper', t = themes[id];
  const s = t.schemes[prefs.scheme[id] || 0] || t.schemes[0], body = document.body;
  body.dataset.theme = id.startsWith('ext:') ? 'custom' : id;
  body.dataset.tone = luminance(s.v['--bg']) > 0.35 ? 'light' : 'dark';
  document.documentElement.style.colorScheme = body.dataset.tone;
  for (const [k, v] of Object.entries(s.v)) body.style.setProperty(k, v);
  body.style.setProperty('--text', (prefs.fontSize || 14) + 'px');
  const zoom = { normal: 1, big: 1.15, huge: 1.3 }[prefs.uiSize] || 1;
  // The app window zooms like a browser does; a plain browser tab uses CSS zoom instead.
  if (window.ipc) native('zoom:' + zoom); else document.documentElement.style.zoom = zoom === 1 ? '' : zoom;
  kind = prefs.backdrop === 'auto' ? t.backdrop || 'none' : prefs.backdrop;
  body.dataset.backdrop = kind;
  recolourTerminals(); redrawDiagrams(); drawBackdrop();
}

/* ---------- Backdrop: one still frame, or about 20 a second if asked for ---------- */
const BAYER = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
const STARS = Array.from({ length: 110 }, () => [Math.random(), Math.random(), Math.random()]);
const calm = matchMedia('(prefers-reduced-motion: reduce)');
let timer = null, t = 0;
export function drawBackdrop() {
  clearTimeout(timer);
  const cv = $('#backdrop'), show = kind !== 'none' && !S.activeId && S.view === 'chat';
  cv.hidden = !show;
  if (!show) return;
  const d = Math.min(devicePixelRatio || 1, 2), w = cv.clientWidth, h = cv.clientHeight;
  if (cv.width !== w * d || cv.height !== h * d) { cv.width = w * d; cv.height = h * d; }
  const g = cv.getContext('2d'), css = getComputedStyle(document.body), c = n => css.getPropertyValue(n).trim();
  g.setTransform(d, 0, 0, d, 0, 0);
  g.clearRect(0, 0, w, h);
  g.fillStyle = g.strokeStyle = c('--muted'); g.lineWidth = 1;
  const each = (gap, f) => { for (let y = gap; y < h; y += gap) for (let x = gap; x < w; x += gap) f(x, y); };
  if (kind === 'dots') { g.globalAlpha = 0.16; each(28, (x, y) => g.fillRect(x, y, 1.5, 1.5)); }
  else if (kind === 'grid') { g.globalAlpha = 0.09; for (let x = 0.5; x < w; x += 32) { g.beginPath(); g.moveTo(x, 0); g.lineTo(x, h); g.stroke(); } for (let y = 0.5; y < h; y += 32) { g.beginPath(); g.moveTo(0, y); g.lineTo(w, y); g.stroke(); } }
  else if (kind === 'dither') { g.globalAlpha = 0.09; each(10, (x, y) => { const v = 0.24 + (Math.sin(x * 0.012 + t) + Math.cos(y * 0.012 - t * 0.7)) * 0.11; if (v > (BAYER[((y / 10) & 3) * 4 + ((x / 10) & 3)] + 0.5) / 16) g.fillRect(x, y, 3, 3); }); }
  else if (kind === 'ascii') { g.globalAlpha = 0.14; g.font = '11px Consolas, monospace'; each(28, (x, y) => g.fillText('.:+-*='[Math.abs(Math.floor(Math.sin(x * 0.03 + t) * 4 + Math.cos(y * 0.03 - t) * 4)) % 6], x, y)); }
  else if (kind === 'stars') { for (const [x, y, z] of STARS) { g.globalAlpha = 0.12 + z * 0.3; g.fillRect(((x + t * 0.01 * z) % 1) * w, y * h, 1 + z, 1 + z); } }
  else {
    g.strokeStyle = c('--primary'); g.globalAlpha = 0.14;
    for (let i = 0; i < (kind === 'waves' ? 7 : 1); i++) {
      g.beginPath();
      for (let x = 0; x <= w; x += 8) g.lineTo(x, kind === 'waves' ? h * (0.15 + i * 0.13) + Math.sin(x * 0.008 + t + i) * 24 + Math.cos(x * 0.004 - t * 0.6) * 14 : h * 0.86 + Math.sin(x * 0.03 + t * 3) * 14 * Math.cos(x * 0.006 - t));
      g.stroke();
    }
  }
  g.globalAlpha = 1;
  if (prefs.motion && !calm.matches && !document.hidden && kind !== 'dots' && kind !== 'grid') { t += 0.04; timer = setTimeout(() => requestAnimationFrame(drawBackdrop), 50); }
}
