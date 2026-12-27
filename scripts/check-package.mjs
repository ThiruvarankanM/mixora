// Records a clip with sound through a running Mixora: node scripts/check-package.mjs <port>
import assert from 'node:assert/strict';
import { mkdtempSync, rmSync, statSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { once } from 'node:events';
import { setTimeout as sleep } from 'node:timers/promises';

const dir = mkdtempSync(join(tmpdir(), 'mixora-package-'));
const ws = new WebSocket(`ws://127.0.0.1:${process.argv[2]}/api/v1/ws`);
const events = [], replies = [];
let outputs;
ws.onmessage = ({data}) => {
  const message = JSON.parse(data);
  if (message.type === 'event') events.push(message);
  else if (message.type === 'diagnostics') outputs = message.data.outputs;
  else if (!['state', 'operators'].includes(message.type)) replies.push(message);
};
const until = async condition => {
  for (let i = 0; i < 600; i++) {
    if (condition()) return;
    await sleep(50);
  }
  throw Error('Timed out waiting for ' + condition);
};
const apply = async (action, args = {}) => {
  ws.send(JSON.stringify({method: 'apply', action: {action, ...args}}));
  await until(() => replies.length);
  const reply = replies.shift();
  assert.equal(reply.type, 'result', reply.message);
};
try {
  await once(ws, 'open');
  await apply('add_input', {name: 'Tone', source: {type: 'audio',
    path: resolve('crates/mixora-engine/tests/fixtures/tone.wav'),
    playback: {playing: true, looping: true}}});
  const path = join(dir, 'clip.mp4');
  await apply('start_recording', {path});
  await sleep(3000);
  ws.send(JSON.stringify({method: 'get_diagnostics'}));
  await until(() => outputs);
  await apply('stop_recording');
  await until(() => events.some(e => e.event === 'recording_finalized'));
  const {error} = events.find(e => e.event === 'recording_finalized').result;
  assert.equal(error, null);
  assert(outputs.recording.submitted > 0);
  assert(statSync(path).size > 10000);
  console.log(`Recorded ${outputs.recording.submitted} frames with ${outputs.recording.video_factory}, ` +
    `${statSync(path).size} bytes`);
} finally {
  ws.close();
  rmSync(dir, {recursive: true, force: true});
}
