// Builds a throwaway home for the film: a small weather project and made-up chats from
// Claude Code, Codex and Gemini, so nobody's real chats are ever filmed. Then starts Oxide on it.
// node demo.mjs      (stays running; stop with Ctrl+C)
import { spawn, execFileSync } from 'node:child_process';
import { mkdirSync, rmSync, utimesSync, writeFileSync } from 'node:fs';
import { resolve, dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '../../..');
export const WORK = process.env.FILM_DIR || join(ROOT, 'target', 'film');
export const PORT = 4397;
const user = join(WORK, 'user'), code = join(WORK, 'code'), repo = join(code, 'skycast');
const write = (p, s, min = 0) => { mkdirSync(dirname(p), { recursive: true }); writeFileSync(p, s); const t = Date.now() / 1000 - min * 60; utimesSync(p, t, t); };
for (const d of [user, code, join(WORK, 'home')]) rmSync(d, { recursive: true, force: true });

const page = days => `<!doctype html>
<html lang="en">
<meta charset="utf-8">
<title>Skycast</title>
<style>
  body { margin: 0; font: 16px/1.5 "Segoe UI", sans-serif; color: #17303b; background: linear-gradient(#bfe0ea, #eef6f4 60%); min-height: 100vh; }
  main { max-width: 420px; margin: 0 auto; padding: 36px 24px; }
  h1 { font-size: 17px; margin: 0; } .now { font-size: 92px; font-weight: 300; line-height: 1; margin: 18px 0 2px; }
  ul { list-style: none; margin: 30px 0 0; padding: 6px 18px; background: #ffffffb8; border-radius: 16px; }
  li { display: grid; grid-template-columns: 56px 34px 1fr 34px; align-items: center; gap: 10px; padding: 11px 0; border-top: 1px solid #17303b18; }
  li:first-child { border: 0; } i { height: 6px; border-radius: 3px; background: linear-gradient(90deg, #4d9fc0, #eeb04a); }
</style>
<main>
  <h1>Lisbon</h1>
  <div class="now">18°</div>
  <div>Light wind, clear until evening</div>${days ? `
  <ul>
    <li><b>Mon</b><span>12°</span><i style="margin:0 20% 0 10%"></i><span>19°</span></li>
    <li><b>Tue</b><span>13°</span><i style="margin:0 8% 0 16%"></i><span>21°</span></li>
    <li><b>Wed</b><span>11°</span><i style="margin:0 26% 0 0"></i><span>18°</span></li>
    <li><b>Thu</b><span>10°</span><i style="margin:0 40% 0 0"></i><span>16°</span></li>
    <li><b>Fri</b><span>12°</span><i style="margin:0 12% 0 8%"></i><span>20°</span></li>
  </ul>` : ''}
</main>
`;
const appJs = more => `const API = 'https://api.open-meteo.com/v1/forecast';

export function forecastUrl({ lat, lon }) {
  const q = new URLSearchParams({ latitude: lat, longitude: lon, current: 'temperature_2m' });
${more ? "  q.set('daily', 'temperature_2m_max,temperature_2m_min');\n  q.set('forecast_days', '5');\n" : ''}  return API + '?' + q;
}
${more ? `
export const days = d => d.time.map((day, i) => ({
  day, low: Math.round(d.temperature_2m_min[i]), high: Math.round(d.temperature_2m_max[i]),
}));
` : ''}`;
write(join(repo, 'index.html'), page(false)); write(join(repo, 'app.js'), appJs(false));
write(join(repo, 'package.json'), JSON.stringify({ name: 'skycast', type: 'module', scripts: { test: 'node --test' } }, null, 2) + '\n');
write(join(repo, 'README.md'), '# Skycast\n\nA small weather page.\n');
const git = (...a) => execFileSync('git', ['-c', 'user.name=Demo', '-c', 'user.email=demo@example.com', '-c', 'core.autocrlf=false', ...a], { cwd: repo, stdio: 'ignore' });
git('init'); git('add', '.'); git('commit', '-m', 'Skycast');
write(join(repo, 'index.html'), page(true)); write(join(repo, 'app.js'), appJs(true));

// ── chats from other apps, in those apps' own file formats
const ago = min => new Date(Date.now() - min * 60000).toISOString();
const claude = (n, title, dir, min, turns) => write(join(user, '.claude/projects/demo', `demo-${n}.jsonl`), [
  ...turns.map(([who, text, tool], i) => JSON.stringify({ type: who, sessionId: `demo-${n}`, cwd: join(code, dir), timestamp: ago(min - i / 10),
    message: { role: who, ...(who === 'assistant' ? { model: 'claude-opus-5-6' } : {}), content: tool ? [{ type: 'tool_use', name: tool, input: { file_path: text } }] : who === 'user' ? text : [{ type: 'text', text }] } })),
  JSON.stringify({ type: 'ai-title', aiTitle: title, sessionId: `demo-${n}` })].join('\n'), min);
const codex = (n, dir, min, ask, answer) => write(join(user, '.codex/sessions/2026/12/20', `rollout-2026-12-20T10-00-${10 + n}-demo-codex-${n}.jsonl`), [
  { type: 'session_meta', payload: { id: `demo-codex-${n}`, cwd: join(code, dir), timestamp: ago(min) } }, { type: 'turn_context', payload: { model: 'gpt-6.1-sol' } },
  { type: 'response_item', payload: { type: 'message', role: 'user', content: [{ type: 'input_text', text: ask }] } },
  { type: 'response_item', payload: { type: 'message', role: 'assistant', content: [{ type: 'output_text', text: answer }] } }].map(x => JSON.stringify({ timestamp: ago(min), ...x })).join('\n'), min);

claude(1, 'Five-day forecast', 'skycast', 4, [
  ['user', "Add a five-day forecast under today's weather"],
  ['assistant', 'app.js', 'Read'], ['assistant', 'index.html', 'Read'], ['assistant', 'app.js', 'Edit'], ['assistant', 'index.html', 'Edit'],
  ['assistant', `The page now shows the next five days under today's weather.

- One request still does it all: the daily highs and lows come with the current temperature.
- Each bar shows where that day sits between the coldest and the warmest of the week.

| Day | Low | High |
|---|---|---|
| Mon | 12° | 19° |
| Tue | 13° | 21° |
| Wed | 11° | 18° |

I changed \`app.js\` and \`index.html\`. Nothing else was touched.`]]);
const small = [['Rename the invoice columns', 'ledger', 65], ['Why is the build slow?', 'ledger', 190], ['Weekly report as a table', 'reports', 1500], ['Write the release notes', 'skycast', 1700], ['Sort photos by place', 'photo-box', 2900], ['Garden watering plan', 'home', 4400], ['Fix the menu on phones', 'bakery-site', 5900], ['Explain this regex', 'ledger', 8800]];
small.forEach(([t, d, m], i) => claude(i + 2, t, d, m, [['user', t], ['assistant', 'Done. The details are below.']]));
[['Add tests for the forecast request', 'skycast', 40], ['Move the shop to the new database', 'bakery-site', 1600], ['Find the memory leak', 'photo-box', 3100], ['Dark mode for the reports', 'reports', 7300], ['Speed up the search', 'photo-box', 9900]]
  .forEach(([t, d, m], i) => codex(i + 1, d, m, t, 'All done, and the tests pass.'));

const exe = process.env.OXIDE_DAEMON || join(ROOT, 'target/debug/oxide-daemon.exe');
const p = spawn(exe, { stdio: 'inherit', cwd: repo, env: { ...process.env, USERPROFILE: user, HOME: user, OXIDE_HOME: join(WORK, 'home'), OXIDE_PORT: String(PORT), OXIDE_NO_KEYCHAIN: '1', OXIDE_UI_DIR: join(ROOT, 'ui') } });
p.on('exit', c => process.exit(c ?? 0));
console.log('demo home in', WORK);
