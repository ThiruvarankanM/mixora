// Run on a desktop nobody needs, after building the app: it fills the displays and records them.
// Needs Node 22+ and FFmpeg. MIXORA_DISPLAYS is the number of displays, 1 without it.
import assert from 'node:assert/strict';
import { spawn, execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { once } from 'node:events';
import { setTimeout as sleep } from 'node:timers/promises';

const dir = mkdtempSync(join(tmpdir(), 'mixora-screens-'));
const show = join(dir, 'show.json');
writeFileSync(show, JSON.stringify({
  mixora_show: 1,
  format: {width: 640, height: 360, frame_rate: {num: 30, den: 1}},
  inputs: [], preview: null, program: null, next_id: 1,
}));
const count = Number(process.env.MIXORA_DISPLAYS ?? 1);
const run = (program, ...args) => execFileSync(program, args, {maxBuffer: 1 << 28});

// The place of each display on the desktop. macOS records one display at a time.
function places() {
  if (process.platform === 'darwin') return Array(count).fill([0, 0, 0, 0]);
  const said = process.platform === 'linux'
    ? run('xrandr', '--query').toString()
    : run('powershell', '-Command', `Add-Type -AssemblyName System.Windows.Forms
        [System.Windows.Forms.Screen]::AllScreens.Bounds |
          ForEach-Object { " connected $($_.Width)x$($_.Height)+$($_.X)+$($_.Y)" }`).toString();
  return [...said.matchAll(/ connected .*?(\d+)x(\d+)\+(-?\d+)\+(-?\d+)/g)].map(m => m.slice(1).map(Number));
}

const displays = places();
console.log('Displays:', JSON.stringify(displays));
assert(displays.length >= count, 'a display is missing');

function look(display) {
  const [width, height, x, y] = displays[display - 1];
  let from;
  if (process.platform === 'darwin') {
    const file = join(dir, 'look.png');
    run('screencapture', '-x', `-D${display}`, file);
    from = ['-i', file];
  } else if (process.platform === 'linux') {
    from = ['-f', 'x11grab', '-draw_mouse', '0', '-video_size', `${width}x${height}`,
      '-i', `${process.env.DISPLAY}+${x},${y}`];
  } else {
    from = ['-f', 'gdigrab', '-draw_mouse', '0', '-offset_x', x, '-offset_y', y,
      '-video_size', `${width}x${height}`, '-i', 'desktop'];
  }
  const ppm = run('ffmpeg', '-v', 'error', ...from, '-frames:v', '1', '-pix_fmt', 'rgb24',
    '-c:v', 'ppm', '-f', 'image2pipe', '-');
  const [head, w, h] = ppm.subarray(0, 30).toString('latin1').match(/^P6\s(\d+) (\d+)\s255\s/);
  return {width: Number(w), height: Number(h), pixels: ppm.subarray(head.length)};
}

// Displays have colour profiles, so red is not exactly red.
function name([r, g, b]) {
  const [low, , high] = [r, g, b].toSorted((x, y) => x - y);
  if (high < 40) return 'black';
  if (high < 140 || low > 120) return 'other';
  return high === r ? 'red' : high === g ? 'green' : 'blue';
}

const at = ({width, pixels}, x, y) => name(pixels.subarray((y * width + x) * 3));

// The picture is 16:9: it touches two sides of the display and leaves only black beside it.
function filled(picture, colour) {
  const {width, height} = picture;
  const [w, h] = [Math.min(width, height * 16 / 9), Math.min(height, width * 9 / 16)];
  for (let i = 0; i <= 20; i++) {
    for (let j = 0; j <= 20; j++) {
      const x = Math.min(width - 1, Math.floor(width * i / 20));
      const y = Math.min(height - 1, Math.floor(height * j / 20));
      const edge = (place, all, used) => Math.abs(place - all / 2) - used / 2;
      const out = Math.max(edge(x, width, w), edge(y, height, h));
      if (Math.abs(out) < 3 && (w < width || h < height)) continue;
      if (at(picture, x, y) !== (out > 0 ? 'black' : colour)) return false;
    }
  }
  return true;
}

function colours(picture) {
  const seen = new Set();
  for (let y = 0; y < picture.height; y += 8) {
    for (let x = 0; x < picture.width; x += 8) seen.add(at(picture, x, y));
  }
  return seen;
}

function sketch(display) {
  const picture = look(display);
  console.log(`Display ${display}, ${picture.width}x${picture.height}:`);
  for (let j = 0; j < 12; j++) {
    const row = Array.from({length: 24}, (_, i) =>
      at(picture, Math.floor(picture.width * (i + 0.5) / 24), Math.floor(picture.height * (j + 0.5) / 12)));
    console.log(row.map(colour => colour[0]).join(''));
  }
}

async function until(what, condition) {
  const end = Date.now() + 60000;
  while (!(await condition())) {
    if (Date.now() > end) {
      for (let display = 1; display <= count; display++) sketch(display);
      assert.fail(`Timed out waiting for: ${what}`);
    }
    await sleep(200);
  }
  console.log(what);
}

const host = '127.0.0.1:29180';
const app = spawn(resolve(process.env.APP ?? 'target/release/mixora'), [show, '--listen', host],
  {cwd: dir, stdio: 'inherit'});
const state = async () => (await (await fetch(`http://${host}/api/v1/state`)).json()).show;
async function apply(action, args = {}) {
  const reply = await fetch(`http://${host}/api/v1/actions`,
    {method: 'POST', headers: {'content-type': 'application/json'}, body: JSON.stringify({action, ...args})});
  assert(reply.ok, `${action}: ${await reply.text()}`);
}
const screen = (number, source, display) => apply('set_screen', {screen: number, source, display});
const shows = (display, colour) => until(`display ${display} is ${colour}`, () => filled(look(display), colour));
const program = {show: 'program'};

try {
  await until('the app answers', () => state().catch(() => null));
  for (const [i, colour] of [[255, 0, 0], [0, 255, 0], [0, 0, 255]].entries()) {
    await apply('add_input', {name: `Input ${i + 1}`, source: {type: 'color', color: [...colour, 255]}});
  }
  await apply('set_program', {input: 1});
  await apply('set_preview', {input: 2});
  for (let display = 1; display <= count; display++) {
    await screen(1, program, display);
    await shows(display, 'red');
  }
  await apply('cut');
  await shows(count, 'green');
  await screen(1, {show: 'input', input: 3}, count);
  await shows(count, 'blue');
  await screen(1, {show: 'multiview'}, count);
  await until('the multiview has every picture', () => {
    const seen = colours(look(count));
    return ['red', 'green', 'blue'].every(colour => seen.has(colour));
  });
  if (count > 1) {
    await screen(1, program, 1);
    await screen(2, {show: 'input', input: 3}, 2);
    await shows(1, 'green');
    await shows(2, 'blue');
    await apply('cut');
    await shows(1, 'red');
    await shows(2, 'blue');
    await screen(2, program, null);
    await until('display 2 is free again', () => !filled(look(2), 'blue'));
    await shows(1, 'red');
  }
  await screen(1, program, null);
  await until('display 1 is free again', () => !filled(look(1), 'red'));
  assert.equal(app.exitCode, null);
  console.log('Every display showed its own picture');
} finally {
  if (app.exitCode === null) {
    app.kill();
    await Promise.race([once(app, 'exit'), sleep(5000)]);
  }
  rmSync(dir, {recursive: true, force: true, maxRetries: 10, retryDelay: 500});
}
