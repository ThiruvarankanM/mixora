// GitHub-hosted diagnostic. Keep every stage on one runner and one engine clock.
import assert from 'node:assert/strict';
import {execFileSync, spawn} from 'node:child_process';
import {once} from 'node:events';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {setTimeout as sleep} from 'node:timers/promises';

const dir = mkdtempSync(join(tmpdir(), 'mixora-capacity-'));
const url = 'rtmp://127.0.0.1:25937/live/test';
const clip = join(dir, 'motion.mp4');
const recording = join(dir, 'recording.mp4');
const stream = join(dir, 'receiver.flv');
let server, receiver, ws, sequence = 0, transmitting = false, finalized;
const pending = new Map();

function call(method, action) {
  const id = ++sequence;
  return new Promise((resolve, reject) => {
    const timeout = setTimeout(() => {
      pending.delete(id);
      reject(Error('No reply to ' + (action?.action ?? method)));
    }, 15000);
    pending.set(id, reply => {
      clearTimeout(timeout);
      if (reply.type === 'error') reject(Error(reply.message));
      else resolve(reply.data ?? reply);
    });
    ws.send(JSON.stringify({id, method, action}));
  });
}
const apply = (action, args = {}) => call('apply', {action, ...args});
async function waitFor(predicate) {
  for (let n = 0; n < 300; n++) {
    if (predicate()) return;
    await sleep(50);
  }
  throw Error('Timed out waiting for ' + predicate);
}

async function stage(name, inputs, outputs = []) {
  await sleep(2000);
  const a = await call('get_diagnostics');
  await sleep(12000);
  const b = await call('get_diagnostics');
  const rendered = b.rendered - a.rendered;
  const missed = b.dropped - a.dropped;
  const phases = Object.fromEntries(Object.entries(b.missed_slots)
    .map(([key, count]) => [key, count - a.missed_slots[key]]));
  const sources = b.sources.map(s => {
    const before = a.sources.find(v => v.input === s.input);
    return {id:s.input, received:s.received - (before?.received ?? 0), age_ms:s.age_ms};
  }).sort((x,y) => x.id - y.id);
  const skipped = Object.fromEntries(outputs.map(key =>
    [key, b.outputs[key].skipped - a.outputs[key].skipped]));
  console.log(JSON.stringify({name, rendered, missed, phases, sources, skipped}));
  assert.equal(Object.values(phases).reduce((x,y) => x+y, 0), missed);
  assert.equal(sources.length, inputs);
  assert.deepEqual(b.failed_inputs, []);
  assert(rendered > 0 && sources.every(s => s.received > 0));
}

try {
  execFileSync('ffmpeg', ['-v','error','-f','lavfi','-i','testsrc2=s=1920x1080:r=60:d=30',
    '-c:v','libx264','-preset','ultrafast',clip]);
  server = spawn('target/release/mixora-server', ['--listen','127.0.0.1:0'],
    {stdio:['ignore','pipe','inherit']});
  const stopped = once(server, 'close');
  const [banner] = await once(server.stdout, 'data', {signal:AbortSignal.timeout(30000)});
  ws = new WebSocket(banner.toString().match(/ws:\/\/\S+/)[0]);
  ws.onmessage = ({data}) => {
    const msg = JSON.parse(data);
    if (msg.event === 'destination_changed') transmitting = msg.status === 'transmitting';
    if (msg.event === 'recording_finalized') finalized = msg.result;
    pending.get(msg.id)?.(msg);
    pending.delete(msg.id);
  };
  await once(ws, 'open', {signal:AbortSignal.timeout(10000)});
  await stage('empty', 0);
  for (let input = 1; input <= 6; input++) {
    await apply('add_input', {name:'Clip ' + input, source:{type:'video', path:clip,
      playback:{playing:true, looping:true}}});
    if (input === 1) {
      await apply('set_program', {input});
      await stage('one input', 1);
    } else if (input === 2) {
      await apply('set_preview', {input});
    } else {
      await apply('set_transform', {input, transform:{scale:0.2, x:0.2*(input-4)}});
      await apply('set_overlay', {channel:11-input, input});
    }
    if (input === 4) {
      await stage('four inputs', 4);
      await apply('start_recording', {path:recording});
      await stage('record', 4, ['recording']);
      receiver = spawn('ffmpeg', ['-nostdin','-v','error','-listen','1','-i',url,
        '-map','0','-c','copy',stream], {stdio:'inherit'});
      await sleep(750);
      await apply('start_streaming', {destinations:[url]});
      await waitFor(() => transmitting);
    }
    if (input >= 4) await stage('record and stream ' + input, input, ['recording','streaming']);
  }
  const drained = once(receiver, 'close', {signal:AbortSignal.timeout(30000)});
  await apply('stop_streaming');
  await apply('stop_recording');
  await waitFor(() => finalized);
  assert(!finalized.error);
  assert.equal((await drained)[0], 0);
  ws.close();
  server.kill('SIGINT');
  assert.equal((await stopped)[0], 0);
  for (const path of [recording, stream]) {
    const frames = execFileSync('ffprobe', ['-v','error','-count_packets','-select_streams','v:0',
      '-show_entries','stream=nb_read_packets','-of','csv=p=0',path], {encoding:'utf8'});
    assert(Number(frames) > 0);
    console.log(path, 'video packets', frames.trim());
  }
} finally {
  ws?.close();
  for (const child of [server, receiver]) {
    if (child && child.exitCode === null && child.signalCode === null) child.kill('SIGKILL');
  }
  rmSync(dir, {recursive:true, force:true});
}
