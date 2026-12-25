// Small interface kit: event delegation, toasts, menus and dialogs.
import { html, raw } from './util.js';
import { icon } from './icons.js';

export const $ = (sel, root = document) => root.querySelector(sel);
export const $$ = (sel, root = document) => [...root.querySelectorAll(sel)];
export const put = (el, markup) => { if (el) el.innerHTML = String(markup); };

/* Clicks, changes and typing are handled by name (`data-act`, `data-change`, `data-input`), so the
   page needs no inline scripts and its Content-Security-Policy can forbid them. */
const actions = {};
export const on = map => Object.assign(actions, map);
export const has = name => name in actions;
export async function run(name, data = {}, el = null, ev = null) {
  const f = actions[name];
  if (!f) { console.error('no action named', name); return; }
  try { await f(data, el, ev); } catch (e) { toast(e.message || String(e), 'error'); }
}
function delegate(type, attr) {
  document.addEventListener(type, ev => {
    const el = ev.target.closest?.(`[data-${attr}]`);
    if (!el || el.disabled) return;
    if (type === 'click' && el.closest('.menu')) closeMenu();
    run(el.dataset[attr], el.dataset, el, ev);
  });
}
export function startDelegation() {
  delegate('click', 'act');
  delegate('change', 'change');
  delegate('input', 'input');
  document.addEventListener('pointerdown', ev => { if (menuEl && !menuEl.contains(ev.target) && !menuAnchor?.contains(ev.target)) closeMenu(); });
}

/* ---------- Toasts ---------- */
export function toast(message, kind = 'info', action = null) {
  const host = $('#toasts');
  if (!host) return;
  const el = document.createElement('div');
  el.className = `toast ${kind}`;
  el.setAttribute('role', kind === 'error' ? 'alert' : 'status');
  put(el, html`${kind === 'error' ? icon('alert') : ''}<span>${message}</span>`);
  if (action) {
    const b = document.createElement('button');
    b.className = 'btn sm'; b.textContent = action.label;
    b.onclick = () => { el.remove(); action.run(); };
    el.append(b);
  }
  host.append(el);
  while (host.children.length > 3) host.firstChild.remove();
  setTimeout(() => el.remove(), kind === 'error' || action ? 8000 : 3200);
}

/* ---------- Menus ---------- */
let menuEl = null, menuAnchor = null;
export const menuOpen = () => !!menuEl;
export function closeMenu() {
  if (!menuEl) return false;
  menuEl.remove(); menuEl = null;
  menuAnchor?.setAttribute('aria-expanded', 'false');
  menuAnchor = null;
  return true;
}
/** items: {label, note, act, data, icon, on, danger, disabled} | {title} | '-' */
export function menu(anchor, items, { align = 'start', wide = false } = {}) {
  if (menuAnchor === anchor) { closeMenu(); return; }
  closeMenu();
  const el = document.createElement('div');
  el.className = `menu${wide ? ' wide' : ''}`;
  el.setAttribute('role', 'menu');
  put(el, html`${items.filter(Boolean).map(it => it === '-' ? raw('<hr>')
    : it.title ? html`<div class="menu-title">${it.title}</div>`
      : html`<button role="menuitem" class="${it.danger ? 'danger' : ''} ${it.on ? 'on' : ''}" data-act="${it.act}" ${raw(it.disabled ? 'disabled' : '')} ${
        Object.entries(it.data || {}).map(([k, v]) => html` data-${k}="${v ?? ''}"`)}>
        ${it.icon ? icon(it.icon) : it.on !== undefined ? html`<span class="tick">${it.on ? icon('check') : ''}</span>` : ''}
        <span class="menu-text"><span>${it.label}</span>${it.note ? html`<small>${it.note}</small>` : ''}</span>${it.end ? html`<span class="menu-end">${it.end}</span>` : ''}</button>`)}`);
  document.body.append(el);
  const r = anchor.getBoundingClientRect(), w = el.offsetWidth, h = el.offsetHeight;
  const x = align === 'end' ? r.right - w : r.left;
  el.style.left = Math.max(8, Math.min(x, innerWidth - w - 8)) + 'px';
  const below = r.bottom + 6;
  el.style.top = (below + h <= innerHeight - 8 ? below : Math.max(8, r.top - h - 6)) + 'px';
  menuEl = el; menuAnchor = anchor;
  anchor.setAttribute('aria-expanded', 'true');
  el.addEventListener('keydown', ev => {
    const btns = $$('button:not(:disabled)', el), i = btns.indexOf(document.activeElement);
    if (ev.key === 'ArrowDown') { ev.preventDefault(); btns[(i + 1) % btns.length]?.focus(); }
    if (ev.key === 'ArrowUp') { ev.preventDefault(); btns[(i - 1 + btns.length) % btns.length]?.focus(); }
    if (ev.key === 'Tab') closeMenu();
  });
  (el.querySelector('button.on:not(:disabled)') || el.querySelector('button:not(:disabled)'))?.focus({ preventScroll: true });
}

/* ---------- Dialogs (native <dialog>: focus trap, Esc and backdrop come with it) ---------- */
export function dialog({ title, body, foot, cls = '', onClose }) {
  const d = document.createElement('dialog');
  d.className = `dialog ${cls}`;
  put(d, html`<form method="dialog" class="dialog-in">
    <header><h2>${title}</h2><button type="button" class="icon-btn" data-close aria-label="Close">${icon('close')}</button></header>
    <div class="dialog-body">${body}</div>${foot ? html`<footer>${foot}</footer>` : ''}</form>`);
  d.addEventListener('click', ev => { if (ev.target === d || ev.target.closest('[data-close]')) d.close(); });
  d.addEventListener('submit', ev => ev.preventDefault());
  d.addEventListener('close', () => { d.remove(); onClose?.(); });
  document.body.append(d);
  d.showModal();
  return d;
}

export function confirmBox({ title, text, ok = 'Continue', danger = false }) {
  return new Promise(resolve => {
    let answer = false;
    const d = dialog({
      title, cls: 'small', body: html`<p>${text}</p>`,
      foot: html`<button type="button" class="btn" data-close>Cancel</button><button type="button" class="btn ${danger ? 'danger' : 'primary'}" id="dlg-ok" autofocus>${ok}</button>`,
      onClose: () => resolve(answer),
    });
    $('#dlg-ok', d).onclick = () => { answer = true; d.close(); };
  });
}

export function promptBox({ title, label, value = '', ok = 'Save', placeholder = '', options = [] }) {
  return new Promise(resolve => {
    let answer = null;
    const d = dialog({
      title, cls: 'small',
      body: html`<label class="field"><span>${label}</span><input id="dlg-in" value="${value}" placeholder="${placeholder}" list="dlg-list" autocomplete="off" autofocus></label>
        <datalist id="dlg-list">${options.map(o => html`<option value="${o}"></option>`)}</datalist>`,
      foot: html`<button type="button" class="btn" data-close>Cancel</button><button type="submit" class="btn primary">${ok}</button>`,
      onClose: () => resolve(answer),
    });
    const input = $('#dlg-in', d);
    input.select();
    d.addEventListener('submit', () => { answer = input.value.trim(); d.close(); });
  });
}

export async function copyText(text, button) {
  await navigator.clipboard.writeText(text);
  if (!button) { toast('Copied'); return; }
  const old = button.innerHTML;
  button.textContent = 'Copied';
  setTimeout(() => { button.innerHTML = old; }, 1200);
}

/** Drag handle that resizes something. `apply(delta)` gets the distance from the start. */
export function resizer(handle, start, apply, done) {
  handle.addEventListener('pointerdown', ev => {
    ev.preventDefault();
    const x0 = ev.clientX, w0 = start();
    handle.setPointerCapture(ev.pointerId);
    document.body.classList.add('resizing');
    const move = e => apply(w0, e.clientX - x0);
    const up = () => {
      handle.removeEventListener('pointermove', move);
      document.body.classList.remove('resizing');
      done?.();
    };
    handle.addEventListener('pointermove', move);
    handle.addEventListener('pointerup', up, { once: true });
    handle.addEventListener('pointercancel', up, { once: true });
  });
}
