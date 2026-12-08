// Renders film.html frame by frame with headless Edge and pipes JPEG frames into ffmpeg.
// node render.mjs stills 1.5 6 12 ...      -> out/still-<t>.jpg
// node render.mjs video                    -> out/OXIDE-intro.mp4 (60 fps, with soundtrack)
import { launch } from './cdp.mjs';
import { spawn } from 'node:child_process';
import { writeFileSync } from 'node:fs';

const URL = 'http://127.0.0.1:5590/film.html?render';
const OUT = 'C:/oxide-demo/film/out';
const [mode, ...rest] = process.argv.slice(2);
const b = await launch({ port: 9335, width: 1920, height: 1080, scale: 1, profile: 'C:/oxide-demo/edge-profile-render' });
await b.goto(URL);
await b.eval('window.READY');
const frame = (t) => b.eval(`frameJPEG(${t}, 0.95)`);

if (mode === 'stills') {
  for (const t of rest) {
    writeFileSync(`${OUT}/still-${t}.jpg`, Buffer.from(await frame(+t), 'base64'));
    console.log('still', t);
  }
} else if (mode === 'video') {
  const FPS = 60, DUR = await b.eval('DUR');
  const n = Math.round(DUR * FPS);
  const ff = spawn('ffmpeg', ['-y', '-loglevel', 'error',
    '-f', 'image2pipe', '-framerate', String(FPS), '-c:v', 'mjpeg', '-i', '-',
    '-i', `${OUT}/soundtrack.wav`,
    '-c:v', 'libx264', '-preset', 'slow', '-crf', '17', '-pix_fmt', 'yuv420p', '-profile:v', 'high', '-tune', 'animation',
    '-c:a', 'aac', '-b:a', '192k', '-shortest', '-movflags', '+faststart', `${OUT}/OXIDE-intro.mp4`], { stdio: ['pipe', 'inherit', 'inherit'] });
  const t0 = Date.now();
  for (let i = 0; i < n; i++) {
    const buf = Buffer.from(await frame(i / FPS), 'base64');
    if (!ff.stdin.write(buf)) await new Promise(r => ff.stdin.once('drain', r));
    if (i % 300 === 0) console.log(`frame ${i}/${n}  ${((Date.now() - t0) / 1000).toFixed(0)}s`);
  }
  ff.stdin.end();
  await new Promise(r => ff.on('close', r));
  console.log('video done', ((Date.now() - t0) / 1000).toFixed(0) + 's');
}
b.close();
process.exit(0);
