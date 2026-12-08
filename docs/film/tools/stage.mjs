// Runs real agent turns in the demo daemon so the screens show genuine work.
// node stage.mjs <step>   steps: forecast | review | tests | browser-hold | browser-finish
import { call, newChat, turn } from './api.mjs';
import { writeFileSync, readFileSync, existsSync } from 'node:fs';

const STATE = 'C:/oxide-demo/film/out/stage.json';
const st = existsSync(STATE) ? JSON.parse(readFileSync(STATE, 'utf8')) : {};
const save = () => writeFileSync(STATE, JSON.stringify(st, null, 2));
const step = process.argv[2];

if (step === 'forecast') {
  const s = await newChat('Skycast: 5-day forecast', 'claude_cli', 'auto_edit');
  st.forecast = s.id; save();
  await turn(s.id, 'Add a 5-day forecast under the current temperature (daily max/min from the same Open-Meteo call). Keep it small and match the existing style.');
  console.log('forecast done', s.id);
}
if (step === 'tests') {
  const s = await newChat('Tests for the API client', 'codex_cli', 'auto_edit');
  st.tests = s.id; save();
  await turn(s.id, 'Add a tiny test for the URL builder in app.js using node:test (export what you need, no new dependencies). Run it.');
  console.log('tests done', s.id);
}
if (step === 'review') {
  const s = await newChat('Review the forecast code', 'antigravity_cli', 'ask');
  st.review = s.id; save();
  await turn(s.id, 'Review app.js for bugs in three short bullet points. Do not edit files.');
  console.log('review done', s.id);
}
if (step === 'browser-hold') {
  // Leaves the browser_open gate pending so it can be filmed. Approves the terminal gate.
  const s = await newChat('Check the app in the browser', 'claude_cli', 'ask');
  st.browser = s.id; save();
  await turn(s.id, 'Start the app with the oxide terminal_run tool (python -m http.server 8765 in this folder), then open http://localhost:8765 with the oxide browser_open tool and tell me in two lines what the page shows.', {
    onGate: async (g) => {
      if (g.kind === 'browser_action' && !st.held2) {
        st.held2 = true;
        st.heldGate = g.gate_id; save();
        console.log('HOLDING gate', g.gate_id, '- film it, then run browser-finish');
        while (!existsSync('C:/oxide-demo/film/out/release-gate')) await new Promise(r => setTimeout(r, 1000));
      }
      await call('POST', `/gates/${g.gate_id}/resolve`, { decision: 'approve_once' });
    },
  });
  console.log('browser done', s.id);
}
