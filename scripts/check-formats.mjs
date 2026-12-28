// Records a show in every picture size and frame rate. Run with Node 22+, FFmpeg and a built mixora-server.
import assert from 'node:assert/strict';
import { spawn, execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { once } from 'node:events';
import { createInterface } from 'node:readline';
import { setTimeout as sleep } from 'node:timers/promises';

const servers = new Set();
process.on('exit', () => servers.forEach(server => server.kill()));
const dir = mkdtempSync(join(tmpdir(), 'mixora-formats-'));
const rates = [[24000, 1001], [24, 1], [25, 1], [30000, 1001], [30, 1], [50, 1], [60000, 1001], [60, 1], [120, 1]];
const sizes = [[1280, 720], [1920, 1080], [2560, 1440], [3840, 2160], [1080, 1920], [2160, 3840]];
const small = rates.map(rate => [640, 360, ...rate]);
const large = sizes.map(size => [...size, 30, 1]);

async function check([width, height, num, den]) {
  const quick = width < 1000;
  const name = `${width}x${height}-${num}-${den}`;
  const [show, path] = [join(dir, `${name}.json`), join(dir, `${name}.mp4`)];
  const format = {width, height, frame_rate: {num, den}};
  writeFileSync(show, JSON.stringify({
    mixora_show: 1, format, inputs: [], preview: null, program: null, next_id: 1,
  }));
  const server = spawn(process.env.SRV ?? 'target/release/mixora-server',
    ['--listen', '127.0.0.1:0', '--show', show], {stdio: ['ignore', 'pipe', 'inherit']});
  servers.add(server);
  try {
    let host;
    for await (const line of createInterface({input: server.stdout})) {
      host = line.match(/ws:\/\/([\d.:]+)/)?.[1];
      if (host) break;
    }
    assert(host, `${name}: the server did not start`);
    const apply = async (action, args = {}) => {
      const reply = await fetch(`http://${host}/api/v1/actions`, {method: 'POST',
        headers: {'content-type': 'application/json'}, body: JSON.stringify({action, ...args})});
      assert(reply.ok, `${name}: ${action}: ${await reply.text()}`);
    };
    const state = async () => (await (await fetch(`http://${host}/api/v1/state`)).json()).show;
    assert.deepEqual((await state()).format, format);
    await apply('add_input', {name: 'Red', source: {type: 'color', color: [255, 0, 0, 255]}});
    await apply('set_program', {input: 1});
    await apply('start_recording', {path, codec: 'h264'});
    await sleep(2000);
    assert.equal((await state()).last_recording, null, `${name}: the recording ended by itself`);
    await apply('stop_recording');
    const end = Date.now() + 60000;
    let result;
    while (!(result = (await state()).last_recording)) {
      assert(Date.now() < end, `${name}: the recording was not finished`);
      await sleep(100);
    }
    assert.equal(result.error, null);
  } finally {
    if (server.exitCode === null) {
      server.kill();
      await once(server, 'exit');
    }
    servers.delete(server);
  }
  const {streams: [video], frames} = JSON.parse(execFileSync('ffprobe', ['-v', 'error', '-of', 'json',
    '-select_streams', 'v:0', '-show_entries', 'stream=width,height:frame=pts_time', path]));
  assert.deepEqual([video.width, video.height], [width, height]);
  // A busy computer may skip frames, mostly large ones, but the others keep their exact places.
  const places = frames.map(frame => (frame.pts_time - frames[0].pts_time) * num / den);
  for (const place of places) assert(Math.abs(place - Math.round(place)) < 0.05, `${name}: a frame at ${place}`);
  const steps = places.slice(1).map((place, i) => Math.round(place - places[i]));
  assert(steps.length && steps.every(step => step >= 1) && (!quick || steps.includes(1)), `${name}: ${steps}`);
  const pixel = execFileSync('ffmpeg', ['-v', 'error', '-i', path, '-frames:v', '1',
    '-vf', `crop=2:2:${width / 2}:${height / 2}`, '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-']);
  assert(pixel[0] > 200 && pixel[1] < 60 && pixel[2] < 60, `${name}: ${[...pixel]}`);
  console.log(`${width}x${height} at ${(num / den).toFixed(3)}: ${frames.length} frames, ${steps.filter(s => s > 1).length} gaps`);
}

try {
  for (const format of large) await check(format);
  const waiting = [...small];
  await Promise.all([1, 2, 3].map(async () => {
    while (waiting.length) await check(waiting.shift());
  }));
  console.log('Every format was recorded as chosen');
} finally {
  rmSync(dir, {recursive: true, force: true, maxRetries: 10, retryDelay: 500});
}
