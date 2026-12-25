// Ask two to four agents the same thing at once, then keep one answer or merge them.
import { api } from './api.js';
import { html, raw, duration } from './util.js';
import { markdown } from './markdown.js';
import { $, $$, put, on, dialog, toast } from './ui.js';
import { AGENTS, prefs, redraw, agentName, upsertChat, current } from './state.js';
import { agentState } from './home.js';
import { ensureChat } from './composer.js';

let box = null, result = null, chat = null;

function results() {
  put($('#cmp-out', box), html`<div class="cmp">${result.results.map((r, i) => html`<article>
      <header><strong>${agentName(r.driver)}</strong><small>${r.model && r.model !== 'default' ? r.model + ', ' : ''}${duration(r.duration_ms)}</small></header>
      <div class="md">${r.error ? html`<p class="bad">${r.error}</p>` : markdown(r.reply_text)}</div>
      <button class="btn" data-act="compare.keep" data-i="${i}" ${raw(r.error ? 'disabled' : '')}>Keep this answer</button></article>`)}</div>
    ${result.results.filter(r => !r.error).length > 1 ? html`<div class="row"><button class="btn" data-act="compare.merge">Merge into one answer</button><span class="hint">${agentName(current().driver)} combines the best parts.</span></div>` : ''}`);
}

on({
  'compare.open': d => {
    const usable = Object.keys(AGENTS).filter(k => k !== 'auto' && (k !== 'mock' || prefs.simulator) && agentState(k) === 'ready');
    result = null;
    box = dialog({
      title: 'Compare agents', cls: 'big',
      body: html`<label class="field"><span>Question or task</span><textarea id="cmp-text" rows="3" autofocus>${d.text || $('#prompt').value}</textarea></label>
        ${usable.length < 2 ? html`<p class="hint">Comparing needs at least two agents that are set up. <button type="button" class="link" data-act="settings.open" data-tab="agents" data-close>Set one up</button></p>` : html`<fieldset class="checks"><legend>Agents (2 to 4)</legend>${usable.map((k, i) => html`<label><input type="checkbox" value="${k}" ${raw(i < 2 ? 'checked' : '')}>${AGENTS[k].name}</label>`)}</fieldset>`}
        <div id="cmp-out" aria-live="polite"></div>`,
      foot: html`<button type="button" class="btn primary" data-act="compare.run" ${raw(usable.length < 2 ? 'disabled' : '')}>Ask them</button>`,
      onClose: () => { box = null; },
    });
  },
  'compare.run': async (d, el) => {
    const text = $('#cmp-text', box).value.trim(), drivers = $$('input:checked', box).map(i => i.value);
    if (!text) { $('#cmp-text', box).focus(); return; }
    if (drivers.length < 2 || drivers.length > 4) { toast('Pick two to four agents', 'error'); return; }
    el.disabled = true;
    put($('#cmp-out', box), html`<div class="working"><span>${drivers.map(agentName).join(', ')} are working</span></div>`);
    try {
      chat = await ensureChat(text);
      result = await api(`/sessions/${chat.id}/race`, { body: { text, drivers, models: drivers.map(k => prefs.model[k] || null) } });
      if (box) results(); else toast('The comparison is ready, but its window was closed');
    } catch (e) { if (box) put($('#cmp-out', box), html`<p class="bad">${e.message}</p>`); } finally { el.disabled = false; }
  },
  'compare.keep': d => resolve('pick', Number(d.i)),
  'compare.merge': () => resolve('merge', 0),
});

async function resolve(mode, winner) {
  const c = current();
  $$('button', box).forEach(b => { if (b.dataset.act) b.disabled = true; });
  try {
    upsertChat(await api(`/sessions/${chat.id}/race/resolve`, { body: { prompt: result.prompt, mode, winner_index: winner, judge_driver: c.driver, judge_model: c.model || 'default', results: result.results } }));
    box?.close();
    $('#prompt').value = '';
    redraw();
  } finally { if (box) $$('button', box).forEach(b => { b.disabled = false; }); }
}
