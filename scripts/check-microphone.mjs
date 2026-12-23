// Linux only: run with Node 22+, FFmpeg, PulseAudio and a built mixora-server from the workspace root.
import assert from 'node:assert/strict';
import { spawn, spawnSync, execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { once } from 'node:events';
import { setTimeout as sleep } from 'node:timers/promises';

const MICROPHONE = 3000, TONE = 440;
const dir = mkdtempSync(join(tmpdir(), 'mixora-microphone-'));
// A private sound server, so the real one is never touched.
const env = {...process.env, XDG_RUNTIME_DIR: dir, PULSE_RUNTIME_PATH: dir,
  PULSE_STATE_PATH: dir, PULSE_SERVER: `unix:${dir}/native`};
const pactl = (...args) => execFileSync('pactl', args, {env, encoding: 'utf8'}).trim();
const processes = [];
const start = (command, args, stdio) => {
  const child = spawn(command, args, {env, stdio});
  processes.push(child);
  return child;
};

function level(path, from, seconds, frequency) {
  const {stderr} = spawnSync('ffmpeg', ['-nostdin', '-hide_banner', '-ss', from, '-t', seconds, '-i', path,
    '-vn', '-af', `bandpass=f=${frequency}:width_type=h:w=100,volumedetect`, '-f', 'null', '-'], {encoding: 'utf8'});
  return Number(stderr.match(/mean_volume: (\S+) dB/)[1]);
}

try {
  start('pulseaudio', ['-n', '--daemonize=no', '--exit-idle-time=-1', '--use-pid-file=no',
    '-L', `module-native-protocol-unix socket=${dir}/native auth-anonymous=1`,
    '-L', 'module-null-sink sink_name=speakers',
    '-L', 'module-null-sink sink_name=cable'], ['ignore', 'inherit', 'inherit']);
  for (let i = 0; i < 50 && spawnSync('pactl', ['info'], {env}).status !== 0; i++) await sleep(100);
  pactl('set-default-sink', 'speakers');
  const microphone = pactl('load-module', 'module-remap-source', 'master=cable.monitor',
    'source_name=microphone', 'source_properties=device.description=TestMicrophone');
  start('ffmpeg', ['-nostdin', '-loglevel', 'error', '-re', '-f', 'lavfi', '-i', `sine=f=${MICROPHONE}:r=48000`,
    '-f', 'pulse', '-device', 'cable', 'microphone'], ['ignore', 'inherit', 'inherit']);
  await sleep(500);

  const server = start(process.env.SRV ?? 'target/release/mixora-server',
    ['--listen', '127.0.0.1:0'], ['ignore', 'pipe', 'inherit']);
  const [line] = await once(server.stdout, 'data', {signal: AbortSignal.timeout(30000)});
  const ws = new WebSocket(line.toString().match(/ws:\/\/\S+/)[0]);
  const pending = new Map(), events = [];
  let sequence = 0;
  ws.onmessage = ({data}) => {
    const message = JSON.parse(data);
    if (message.type === 'event') events.push(message);
    else pending.get(message.id)?.(message);
  };
  await once(ws, 'open');
  const call = body => new Promise((done, fail) => {
    const id = ++sequence;
    const timer = setTimeout(() => fail(Error('No reply to ' + JSON.stringify(body))), 15000);
    pending.set(id, reply => { clearTimeout(timer); done(reply); });
    ws.send(JSON.stringify({id, ...body}));
  });
  const apply = async (action, args = {}) => {
    const reply = await call({method: 'apply', action: {action, ...args}});
    assert.equal(reply.type, 'result', reply.message);
  };
  const failed = async () => (await call({method: 'get_diagnostics'})).data.failed_inputs;

  await apply('add_input', {name: 'Tone', source: {type: 'audio',
    path: resolve('crates/mixora-engine/tests/fixtures/tone.wav'),
    playback: {playing: true, looping: true}}});
  await apply('add_input', {name: 'Microphone', source: {type: 'audio_device', device: 'TestMicrophone'}});
  for (const name of ['One', 'Two', 'Three', 'Four']) {
    await apply('add_input', {name, source: {type: 'color', color: [20, 30, 50, 255]}});
  }
  await sleep(1000);
  assert.deepEqual(await failed(), []);

  const path = join(dir, 'show.mov');
  await apply('start_recording', {path, codec: 'prores'});
  const started = Date.now();
  await sleep(4000);
  assert.deepEqual(await failed(), []);
  pactl('unload-module', microphone);
  const unplugged = Date.now();
  while (!(await failed()).length && Date.now() - unplugged < 10000) await sleep(50);
  const reported = Date.now() - unplugged;
  console.log('Capture streams after unplugging:', pactl('list', 'short', 'source-outputs') || 'none');
  assert.deepEqual((await failed()).map(Number), [2]);
  await sleep(4000);
  await apply('stop_recording');
  const saved = () => events.find(e => e.event === 'recording_finalized');
  for (let i = 0; i < 200 && !saved(); i++) await sleep(50);
  assert.equal(saved()?.result.error, null);

  const after = (unplugged - started) / 1000 + reported / 1000 + 1;
  const [micBefore, micAfter] = [1, after].map(from => level(path, from, 2, MICROPHONE));
  const [toneBefore, toneAfter] = [1, after].map(from => level(path, from, 2, TONE));
  console.log(`Fault reported after ${reported} ms; microphone ${micBefore} -> ${micAfter} dB, ` +
    `tone ${toneBefore} -> ${toneAfter} dB`);
  assert(micBefore > -50 && micAfter < micBefore - 20);
  assert(Math.abs(toneAfter - toneBefore) < 1);
  const {stderr} = spawnSync('ffmpeg', ['-nostdin', '-hide_banner', '-ss', '1', '-i', path, '-vn', '-af',
    `bandpass=f=${TONE}:width_type=h:w=100,silencedetect=n=-50dB:d=0.1`, '-f', 'null', '-'], {encoding: 'utf8'});
  assert(!stderr.includes('silence_start'), stderr);
  console.log('The file kept playing after the microphone was unplugged');
  ws.close();
} finally {
  for (const child of processes.reverse()) child.kill('SIGKILL');
  rmSync(dir, {recursive: true, force: true});
}
