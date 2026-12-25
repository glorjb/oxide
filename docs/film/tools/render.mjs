// Renders film.html frame by frame with headless Edge and pipes the frames into ffmpeg.
// node render.mjs stills 1.5 6 12 ...   -> <film dir>/still-<t>.jpg
// node render.mjs video                 -> <film dir>/oxide-film.mp4 (60 fps; needs soundtrack.wav there)
import { launch } from './cdp.mjs';
import { spawn } from 'node:child_process';
import http from 'node:http';
import { readFile } from 'node:fs/promises';
import { writeFileSync } from 'node:fs';
import { join, resolve, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const WORK = process.env.FILM_DIR || resolve(HERE, '../../target/film');
const files = http.createServer(async (q, r) => {
  const p = new URL(q.url, 'http://x').pathname;
  const f = p === '/film.html' ? join(HERE, 'film.html') : /^\/(shots\.json|shots\/[\w-]+\.jpg)$/.test(p) ? join(WORK, p) : null;
  try { const body = await readFile(f); r.setHeader('content-type', p.endsWith('.html') ? 'text/html' : p.endsWith('.json') ? 'application/json' : 'image/jpeg'); r.end(body); } catch { r.writeHead(404).end(); }
}).listen(0, '127.0.0.1');
await new Promise(r => files.once('listening', r));

const [mode, ...rest] = process.argv.slice(2);
const b = await launch({ port: 9335, width: 1920, height: 1080, scale: 1, profile: join(WORK, 'edge-render') });
await b.goto(`http://127.0.0.1:${files.address().port}/film.html?render`);
await b.eval('READY');
const frame = async t => Buffer.from(await b.eval(`frameJPEG(${t})`), 'base64');

if (mode === 'stills') {
  for (const t of rest) writeFileSync(join(WORK, `still-${t}.jpg`), await frame(+t));
} else if (mode === 'video') {
  const FPS = 60, n = Math.round(await b.eval('DUR') * FPS), out = join(WORK, 'oxide-film.mp4');
  const ff = spawn('ffmpeg', ['-y', '-loglevel', 'error', '-f', 'image2pipe', '-framerate', String(FPS), '-c:v', 'mjpeg', '-i', '-',
    '-i', join(WORK, 'soundtrack.wav'), '-c:v', 'libx264', '-preset', 'slow', '-crf', '20', '-pix_fmt', 'yuv420p', '-tune', 'animation',
    '-c:a', 'aac', '-b:a', '160k', '-shortest', '-movflags', '+faststart', out], { stdio: ['pipe', 'inherit', 'inherit'] });
  const t0 = Date.now();
  for (let i = 0; i < n; i++) {
    if (!ff.stdin.write(await frame(i / FPS))) await new Promise(r => ff.stdin.once('drain', r));
    if (i % 300 === 0) console.log(`frame ${i}/${n}, ${((Date.now() - t0) / 1000).toFixed(0)} s`);
  }
  ff.stdin.end();
  const code = await new Promise(r => ff.on('close', r));
  console.log(code ? 'ffmpeg failed' : out);
}
b.close();
process.exit(0);
