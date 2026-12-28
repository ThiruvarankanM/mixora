// Run with Node 22+, FFmpeg and a built mixora-server from the workspace root.
import assert from 'node:assert/strict';
import { spawn, execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { once } from 'node:events';
import { setTimeout as sleep } from 'node:timers/promises';

const dir = mkdtempSync(join(tmpdir(), 'mixora-recordings-'));
const show = join(dir, 'show.json');
writeFileSync(show, JSON.stringify({
  mixora_show: 1,
  format: {width: 640, height: 360, frame_rate: {num: 30, den: 1}},
  inputs: [], preview: null, program: null, next_id: 1,
}));

// Only a file on a genuinely full device fails the way a full disk does.
let mounted;
function fullFile() {
  const path = join(dir, 'full.mov');
  if (process.platform === 'linux') {
    symlinkSync('/dev/full', path);
    return path;
  }
  if (process.platform !== 'darwin') return null;
  const image = join(dir, 'small.dmg');
  mounted = join(dir, 'small');
  execFileSync('hdiutil', ['create', '-quiet', '-size', '2m', '-fs', 'HFS+', '-volname', 'small', image]);
  execFileSync('hdiutil', ['attach', '-quiet', '-nobrowse', '-mountpoint', mounted, image]);
  return join(mounted, 'full.mov');
}

const probe = (path, ...args) => JSON.parse(execFileSync('ffprobe',
  ['-v', 'error', '-of', 'json', ...args, path], {encoding: 'utf8'}));

function verify({path, submitted}) {
  execFileSync('ffmpeg', ['-v', 'error', '-xerror', '-i', path, '-f', 'null', '-']);
  const {streams} = probe(path, '-count_frames', '-show_entries',
    'stream=codec_type,codec_name,nb_read_frames');
  const video = streams.find(s => s.codec_type === 'video');
  const audio = streams.find(s => s.codec_type === 'audio');
  assert(video && audio, path);
  assert(Number(video.nb_read_frames) >= submitted, `${path}: ${video.nb_read_frames} < ${submitted}`);
  const last = kind => Math.max(...probe(path, '-select_streams', kind, '-show_entries',
    'packet=pts_time').packets.map(p => Number(p.pts_time)));
  const gap = last('v:0') - last('a:0');
  assert(Math.abs(gap) < 0.25, `${path}: audio and video end ${gap} s apart`);
  console.log(`${path.split('/').pop()}: ${video.codec_name}/${audio.codec_name}, ` +
    `${video.nb_read_frames} frames decoded, ends ${gap.toFixed(3)} s apart`);
}

const server = spawn(process.env.SRV ?? 'target/release/mixora-server',
  ['--listen', '127.0.0.1:0', '--show', show], {stdio: ['ignore', 'pipe', 'inherit']});
try {
  const [line] = await once(server.stdout, 'data', {signal: AbortSignal.timeout(30000)});
  const ws = new WebSocket(line.toString().match(/ws:\/\/\S+/)[0]);
  const events = [], pending = new Map();
  let sequence = 0;
  ws.onmessage = ({data}) => {
    const message = JSON.parse(data);
    if (message.type === 'event') events.push(message);
    // State snapshots carry no request ID.
    else pending.get(message.type === 'state' ? 'state' : message.id)?.(message);
  };
  await once(ws, 'open');
  const call = body => new Promise((done, fail) => {
    const id = body.method === 'get_state' ? 'state' : ++sequence;
    const timer = setTimeout(() => fail(Error('No reply to ' + JSON.stringify(body))), 15000);
    pending.set(id, reply => { clearTimeout(timer); pending.delete(id); done(reply); });
    ws.send(JSON.stringify({id, ...body}));
  });
  const apply = async (action, args = {}) => {
    const reply = await call({method: 'apply', action: {action, ...args}});
    assert.equal(reply.type, 'result', reply.message);
  };
  const recording = async () => (await call({method: 'get_diagnostics'})).data.outputs.recording;
  const results = () => events.filter(e => e.event === 'recording_finalized').map(e => e.result);

  await apply('add_input', {name: 'Bars', source: {type: 'test_pattern', pattern: 'color_bars'}});
  await apply('add_input', {name: 'Tone', source: {type: 'audio',
    path: resolve('crates/mixora-engine/tests/fixtures/tone.wav'),
    playback: {playing: true, looping: true}}});
  await apply('set_program', {input: 1});

  const files = [];
  async function record(path, codec, ms = 2000) {
    await apply('start_recording', {path, codec});
    const {recording_id: id} = (await call({method: 'get_state'})).show;
    await sleep(ms);
    return {id, path, stats: await recording()};
  }
  let overlapped = 0;
  for (const [name, codec] of [['a.mp4', 'h264'], ['b.mov', 'h264'], ['c.mkv', 'h264'], ['d.mov', 'prores']]) {
    const file = await record(join(dir, name), codec);
    console.log(`#${file.id} ${name}: ${file.stats.video_factory}`);
    files.push({...file, submitted: file.stats.submitted});
    // The next recording starts while this one is still being written.
    await apply('stop_recording');
    overlapped += Object.keys((await call({method: 'get_state'})).show.finalizing).length;
  }
  const full = fullFile();
  let failed;
  if (full) {
    await apply('start_recording', {path: full, codec: 'prores'});
    failed = (await call({method: 'get_state'})).show.recording_id;
    for (let i = 0; i < 60 && (await recording()); i++) await sleep(100);
    if (await recording()) await apply('stop_recording');
  }
  const last = await record(join(dir, 'last.mp4'), 'h264');
  files.push({...last, submitted: last.stats.submitted});
  for (let i = 0; i < 100 && results().length < files.length - 1 + (full ? 1 : 0); i++) await sleep(100);

  for (const {id, path} of files.slice(0, -1)) {
    assert.deepEqual(results().filter(r => r.recording_id === id), [{recording_id: id, path, error: null}]);
  }
  if (full) {
    const [result, ...more] = results().filter(r => r.recording_id === failed);
    assert.equal(more.length, 0);
    assert.equal(result.path, full);
    assert(result.error);
    console.log(`#${failed} on a full device failed once: ${result.error}`);
  }
  // A controller that missed all finalize events must recover them by ID.
  const reconnected = new WebSocket(line.toString().match(/ws:\/\/\S+/)[0]);
  try {
    const [message] = await once(reconnected, 'message', {signal: AbortSignal.timeout(15000)});
    const snapshot = JSON.parse(message.data).show;
    assert.equal(snapshot.recording_id, last.id);
    assert.deepEqual(snapshot.recording_results, results().reverse());
    assert.deepEqual(snapshot.last_recording, snapshot.recording_results[0]);
    assert.deepEqual(snapshot.finalizing, {});
    console.log('Reconnected controller recovered all completed recording IDs');
  } finally {
    reconnected.close();
  }
  console.log(`${overlapped} recordings were still finalizing when the next command ran`);
  // The last recording is still running: shutdown must finish it.
  const closed = once(server, 'close', {signal: AbortSignal.timeout(30000)});
  ws.close();
  server.kill('SIGINT');
  assert.equal((await closed)[0], 0);
  files.forEach(verify);
  console.log('Every recording reached disk');
} finally {
  if (server.exitCode === null) server.kill('SIGKILL');
  if (mounted) execFileSync('hdiutil', ['detach', '-quiet', '-force', mounted]);
  rmSync(dir, {recursive: true, force: true});
}
