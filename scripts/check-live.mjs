// Run with Node 22+ from the workspace root after building mixora-server.
// MIXORA_TEST_RTMPS names a folder with key.pem and a local.crt this computer trusts.
import assert from 'node:assert/strict';
import { spawn, execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { connect as dial } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { createServer } from 'node:tls';
import { once } from 'node:events';
import { setTimeout as sleep } from 'node:timers/promises';

const dir = mkdtempSync(join(tmpdir(), 'mixora-live-'));
const server = spawn(process.env.SRV ?? 'target/release/mixora-server', ['--listen', '127.0.0.1:0']);
const clients = [];
const receivers = [];
let log = '';
let proxy;
server.stderr.on('data', data => log += data);

async function until(condition) {
  for (let i = 0; i < 200; i++) {
    if (condition()) return;
    await sleep(50);
  }
  throw Error('Timed out waiting for ' + condition);
}

async function connect(url) {
  const ws = new WebSocket(url);
  clients.push(ws);
  const events = [], replies = [];
  ws.onmessage = ({data}) => {
    log += data;
    const msg = JSON.parse(data);
    if (msg.type !== 'operators') (msg.type === 'event' ? events : replies).push(msg);
  };
  async function read() {
    await until(() => replies.length);
    return replies.shift();
  }
  const initial = (await read()).show;
  return {
    initial, events, close: () => ws.close(),
    async diagnostics() {
      ws.send(JSON.stringify({method: 'get_diagnostics'}));
      return (await read()).data;
    },
    async state() {
      ws.send(JSON.stringify({method: 'get_state'}));
      return (await read()).show;
    },
    async apply(action, args = {}, expected = 'result') {
      ws.send(JSON.stringify({method: 'apply', action: {action, ...args}}));
      const reply = await read();
      assert.equal(reply.type, expected, reply.message);
    }
  };
}

try {
  const [line] = await once(server.stdout, 'data', {signal: AbortSignal.timeout(15000)});
  const url = line.toString().match(/ws:\/\/\S+/)[0];
  const a = await connect(url);
  let b = await connect(url);
  for (const name of ['One', 'Two']) {
    await a.apply('add_input', {name, source: {type:'color', color:[20,30,50,255]}});
  }
  await a.apply('set_program', {input:1});
  await a.apply('set_preview', {input:2});
  const move = (position, expected) => a.apply('set_transition_position', {kind:'fade', position}, expected);
  await move(0.5);
  b.close();
  b = await connect(url);
  assert.equal(b.initial.transition.progress, 0.5);
  await move(0);
  for (const client of [a, b]) {
    const {program, preview, transition} = await client.state();
    assert.deepEqual([program, preview, transition], [1, 2, null]);
    assert.equal(client.events.filter(e => e.event === 'transition_cancelled').length, 1);
  }
  await b.apply('cut');
  assert.equal((await a.state()).program, 2);
  const offset = b.events.length;
  await move(0.5);
  await move(1);
  const {program, preview, transition} = await b.state();
  assert.deepEqual([program, preview, transition], [1, 2, null]);
  for (const event of ['program_changed', 'preview_changed', 'transition_completed']) {
    assert.equal(b.events.slice(offset).filter(e => e.event === event).length, 1);
  }
  await a.apply('transition', {kind:'fade', duration_ms:1000});
  await move(0.5, 'error');
  console.log('T-bar recovery passed');
  const destinations = [29176,29177].map(port => 'rtmp://127.0.0.1:' + port + '/live/private-key');
  for (const url of destinations) {
    const receiver = spawn('ffmpeg', ['-nostdin','-loglevel','error','-listen','1','-i',url,
      '-map','0:v:0','-fps_mode','passthrough','-threads','1','-f','framehash','-flush_packets','1','pipe:1']);
    receiver.stderr.resume();
    receiver.frames = 0;
    createInterface({input:receiver.stdout}).on('line', line => {
      if (/^0,/.test(line)) receiver.frames++;
    });
    receivers.push(receiver);
  }
  await sleep(500);
  // FFmpeg's listener speaks no TLS, so it ends in front of the second one.
  const keys = process.env.MIXORA_TEST_RTMPS;
  if (keys) {
    const [key, cert] = ['key.pem', 'local.crt'].map(name => readFileSync(join(keys, name)));
    proxy = createServer({key, cert}, secure => {
      const plain = dial(29177, '127.0.0.1');
      for (const [from, to] of [[secure, plain], [plain, secure]]) {
        from.on('error', () => {}).on('close', () => to.destroy()).pipe(to);
      }
    }).listen(29178, '127.0.0.1');
    destinations[1] = 'rtmps://127.0.0.1:29178/live/private-key';
  }
  await a.apply('start_streaming', {destinations});
  await until(() => a.events.filter(e => e.status === 'transmitting').length === 2);
  await until(() => receivers.every(r => r.frames > 0));
  if (process.env.MIXORA_GPU_NV12 === '1') {
    const path = join(dir, 'simultaneous.mov');
    await a.apply('start_recording', {path, codec:'prores'});
    await sleep(500);
    const {outputs} = await a.diagnostics();
    const format = outputs.streaming.video_factory === 'vtenc_h264' ? 'RGBA' : 'NV12';
    assert.equal(outputs.streaming.input_format, format);
    assert.equal(outputs.recording.input_format, 'RGBA');
    assert(outputs.recording.submitted > 0);
    const previous = receivers[1].frames;
    await until(() => receivers[1].frames > previous);
    await a.apply('stop_recording');
    const saved = () => a.events.find(e => e.event === 'recording_finalized');
    await until(saved);
    assert(!saved().result.error, saved().result.error);
    execFileSync('ffmpeg', ['-v','error','-xerror','-i',path,'-map','0:v:0','-f','null','-']);
    assert.equal((await a.diagnostics()).outputs.streaming.input_format, format);
    console.log(`Simultaneous RGBA recording and ${format} streaming passed`);
  }
  const statuses = index => a.events.filter(e => e.event === 'destination_changed' && e.destination === index)
    .map(e => e.status);
  assert.deepEqual([statuses(0), statuses(1)], [['transmitting'], ['transmitting']]);
  receivers[0].kill('SIGKILL');
  await until(() => a.events.some(e => e.event === 'stream_destination_lost'));
  assert.deepEqual([statuses(0), statuses(1)], [['transmitting', 'failed'], ['transmitting']]);
  const c = await connect(url);
  assert.equal(c.initial.streaming, 2);
  assert.deepEqual(c.initial.destinations, ['failed', 'transmitting']);
  const before = receivers[1].frames;
  // Count decoded frames without FFmpeg duplicating any to fill gaps.
  await until(() => receivers[1].frames >= before + 30);
  assert.deepEqual(a.events.filter(e => e.event === 'stream_destination_lost')
    .map(e => e.destination), [0]);
  assert.deepEqual((await c.state()).destinations, ['failed', 'transmitting']);
  receivers[1].kill('SIGKILL');
  const stops = () => a.events.filter(e => e.event === 'streaming_stopped').length;
  await until(stops);
  await sleep(300);
  assert.equal(stops(), 1);
  assert.equal((await c.state()).streaming, 0);
  assert(!log.includes('private-key'));
  if (keys) console.log('RTMPS survivor verified');
  console.log('RTMP receiver loss and controller reconnect passed');
} finally {
  for (const ws of clients) ws.close();
  for (const r of receivers) r.kill('SIGKILL');
  proxy?.close();
  server.kill('SIGINT');
  await sleep(1000);
  rmSync(dir, {recursive:true, force:true, maxRetries:10, retryDelay:500});
}
