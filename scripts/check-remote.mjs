// Run with Node 22+ from the workspace root after building mixora-server. Clicks through the browser remote.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { once } from 'node:events';
import { setTimeout as sleep } from 'node:timers/promises';

const dir = mkdtempSync(join(tmpdir(), 'mixora-remote-'));
const binary = resolve(process.env.SRV ?? 'target/release/mixora-server');
const PNG = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';

const servers = [];

async function until(what, condition, seconds = 15) {
  let last;
  for (let i = 0; i < seconds * 20; i++) {
    last = await condition();
    if (last) return last;
    await sleep(50);
  }
  throw Error(`Timed out waiting for: ${what}`);
}

async function serve(address) {
  const server = spawn(binary, ['--listen', address, '--show', 'show.json'],
    { cwd: dir, stdio: ['ignore', 'pipe', 'inherit'] });
  servers.push(server);
  let said = '';
  server.stdout.on('data', data => said += data);
  // The first start looks at every GStreamer plugin.
  return (await until('the server', () => said.match(/ws:\/\/([^/]+)/), 90))[1];
}

const chrome = process.env.MIXORA_BROWSER ?? {
  darwin: '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  win32: 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe',
}[process.platform] ?? 'google-chrome';
const browser = spawn(chrome, ['--headless=new', '--no-first-run',
  '--remote-debugging-port=0', `--user-data-dir=${join(dir, 'profile')}`, 'about:blank'], { stdio: 'ignore' });
let host;

async function devtools() {
  const file = join(dir, 'profile', 'DevToolsActivePort');
  const [port, path] = await until('the browser', () =>
    existsSync(file) && readFileSync(file, 'utf8').includes('/') && readFileSync(file, 'utf8').split('\n'));
  const socket = new WebSocket(`ws://127.0.0.1:${port}${path}`);
  await once(socket, 'open');
  const waiting = new Map();
  const problems = [];
  let next = 1;
  socket.onmessage = ({ data }) => {
    const { id, method, params, result, error } = JSON.parse(data);
    if (method === 'Runtime.exceptionThrown') problems.push(JSON.stringify(params));
    if (id) waiting.get(id)(error ? Promise.reject(Error(error.message)) : result);
  };
  const call = (method, params = {}, sessionId) => new Promise(done => {
    waiting.set(next, done);
    socket.send(JSON.stringify({ id: next++, method, params, sessionId }));
  });
  return { call, problems, close: () => socket.close() };
}

async function openRemote({ call }) {
  const { targetId } = await call('Target.createTarget', { url: 'about:blank', newWindow: true });
  const { sessionId } = await call('Target.attachToTarget', { targetId, flatten: true });
  const page = (method, params) => call(method, params, sessionId);
  await page('Runtime.enable');
  await page('Page.enable');
  await page('Emulation.setDeviceMetricsOverride', { width: 900, height: 1600, deviceScaleFactor: 1, mobile: false });
  await page('Page.navigate', { url: `http://${host}/` });
  async function run(expression) {
    const { result, exceptionDetails } = await page('Runtime.evaluate', { expression, returnByValue: true });
    assert(!exceptionDetails, `${expression}: ${exceptionDetails?.exception?.description}`);
    return result.value;
  }
  // `what` is a selector, or a selector and the element's exact text or accessible name.
  const find = ([selector, text]) => `[...document.querySelectorAll(${JSON.stringify(selector)})].find(e =>
    ${JSON.stringify(text ?? null)} === null || [e.textContent.trim(), e.ariaLabel].includes(${JSON.stringify(text ?? null)}))`;
  async function place(...what) {
    const at = await until(`${what} on the page`, () => run(`(() => {
      const e = ${find(what)};
      if (!e || e.disabled) return null;
      e.scrollIntoView({ block: 'center' });
      const { left, top, width, height } = e.getBoundingClientRect();
      return width && [left + width / 2, top + height / 2];
    })()`));
    return { x: at[0], y: at[1], button: 'left' };
  }
  const press = (at, clickCount) => page('Input.dispatchMouseEvent', { type: 'mousePressed', clickCount, ...at });
  const release = (at, clickCount) => page('Input.dispatchMouseEvent', { type: 'mouseReleased', clickCount, ...at });
  async function click(...what) {
    const at = await place(...what);
    await press(at, 1);
    await sleep(60);
    await release(at, 1);
  }
  return {
    run, click, place, press, release,
    async doubleClick(...what) {
      const at = await place(...what);
      for (const count of [1, 2]) {
        await press(at, count);
        await sleep(60);
        await release(at, count);
        await sleep(120);
      }
    },
    async key(key, code, ...what) {
      await run(`${find(what)}.focus()`);
      for (const type of ['keyDown', 'keyUp']) {
        await page('Input.dispatchKeyEvent', { type, key, code: key, windowsVirtualKeyCode: code });
      }
    },
    async type(selector, text) {
      await run(`document.querySelector('${selector}').select()`);
      await page('Input.insertText', { text });
    },
    pick: (selector, value) => run(`(() => {
      const e = document.querySelector('${selector}');
      e.value = ${JSON.stringify(String(value))};
      e.dispatchEvent(new Event('change', { bubbles: true }));
    })()`),
    text: selector => run(`document.querySelector('${selector}').textContent`),
  };
}

const state = async () => (await (await fetch(`http://${host}/api/v1/state`)).json()).show;
const becomes = (what, condition) => until(what, async () => condition(await state()));

let tools;
try {
  host = await serve('127.0.0.1:0');
  tools = await devtools();
  const a = await openRemote(tools);
  const b = await openRemote(tools);
  for (const page of [a, b]) await until('a connection', async () => await page.text('#status') === 'Connected');

  await a.click('#setup summary');
  await a.pick('#add-kind', 'test_pattern');
  for (const [i, name] of ['Camera 1', 'Camera 2', 'Camera 3'].entries()) {
    await a.type('#add-name', name);
    await a.click('#add button');
    await until(`${name} on the page`, () => a.run(`document.querySelectorAll('.input').length === ${i + 1}`));
  }
  const [one, two, three] = (await state()).inputs.map(({ id }) => id);
  const tile = number => `.input:nth-child(${number}) .select`;
  const marked = (page, kind, number) => until(`${kind} ${number} on the page`,
    () => page.run(`document.querySelector('.input:nth-child(${number})')?.classList.contains('${kind}')`));

  await a.doubleClick(tile(1));
  await becomes('camera 1 on Program', show => show.program === one);
  await b.click(tile(2));
  await becomes('camera 2 in Preview', show => show.preview === two);
  for (const page of [a, b]) {
    await marked(page, 'program', 1);
    await marked(page, 'preview', 2);
  }
  await b.click('#cut');
  await becomes('the cut', show => show.program === two && show.preview === one);
  await marked(a, 'program', 2);
  await a.pick('#kind', 'wipe');
  await a.type('#duration', '300');
  await a.click('#auto');
  await becomes('the transition', show => show.program === one && show.preview === two && !show.transition);
  console.log('Switching from two pages passed');

  await a.key('PageUp', 33, '#tbar');
  const { transition } = await becomes('a moved T-bar', show => show.transition && show);
  assert.equal(transition.kind, 'wipe');
  await until('the T-bar on the other page', async () => Number(await b.run('document.getElementById("tbar").value')) > 0);
  await a.key('Home', 36, '#tbar');
  await becomes('the T-bar back', show => !show.transition && show.program === one);
  await a.key('End', 35, '#tbar');
  await becomes('the T-bar through', show => !show.transition && show.program === two);
  console.log('T-bar passed');

  // Something changes while the mouse is down: the click still counts.
  const at = await a.place('button', 'Mute Camera 3');
  await a.press(at, 1);
  await b.click(tile(3));
  await marked(b, 'preview', 3);
  await a.release(at, 1);
  await becomes('camera 3 muted', show => show.inputs[2].audio.muted);
  await marked(a, 'preview', 3);
  await until('the mute on the other page', () => b.run(
    `document.querySelector('.input:nth-child(3) .mute').getAttribute('aria-pressed') === 'true'`));
  await a.key('Home', 36, 'input', 'Volume of Camera 3');
  await becomes('camera 3 turned down', show => show.inputs[2].audio.gain_db === -60);
  // Something changes while a fader is in use from the keyboard: it stays in use.
  await b.click(tile(1));
  await marked(a, 'preview', 1);
  assert.equal(await a.run('document.activeElement.ariaLabel'), 'Volume of Camera 3');
  await b.click(tile(3));
  await marked(a, 'preview', 3);
  console.log('Sound passed');

  await a.click('#overlays summary');
  await a.pick('#channels select', three);
  await becomes('an overlay', show => show.overlays[0] === three);
  await until('the overlay on the other page', async () => (await b.text('#overlays summary')).includes('1 active'));

  await a.pick('#add-kind', 'image');
  await a.type('#add-place', join(dir, 'late.png'));
  await a.click('#add button');
  writeFileSync(join(dir, 'late.png'), '');
  await a.place('button', 'Source error · Retry late.png');
  writeFileSync(join(dir, 'late.png'), Buffer.from(PNG, 'base64'));
  await a.click('button', 'Source error · Retry late.png');
  await until('the picture', () => a.run(`!document.querySelector('.failure')`));
  await a.pick('#remove-input', (await state()).inputs[3].id);
  await a.click('#remove button');
  await becomes('the picture gone', show => show.inputs.length === 3);
  console.log('Overlays, retry and removal passed');

  await a.type('#record-path', join(dir, 'take.mkv'));
  await a.click('#record button', 'Record');
  await becomes('a recording', show => show.recording);
  await b.click('#setup summary');
  await b.click('#record button', 'Stop recording');
  await becomes('the end of the recording', show => !show.recording);
  await until('the file', () => existsSync(join(dir, 'take.mkv')) && readFileSync(join(dir, 'take.mkv')).length > 0);
  await a.type('#stream-to', 'nonsense');
  await a.click('#stream button', 'Stream');
  await until('a reason', async () => (await a.text('#error')).length > 0);
  await until('a picture of Program', () => a.run(`document.getElementById('program').naturalWidth > 0`));
  await a.click('#save');
  await until('a saved show', async () => await a.text('#saved') === 'Saved' && existsSync(join(dir, 'show.json')));
  console.log('Recording, errors and saving passed');

  const stopped = once(servers[0], 'exit');
  servers[0].kill('SIGTERM');
  await stopped;
  await until('word of the lost connection', async () => (await a.text('#status')).startsWith('Offline'));
  await serve(host);
  await until('the page to come back', async () => await a.text('#status') === 'Connected');
  await marked(a, 'program', 2);
  assert.deepEqual(tools.problems, []);
  console.log('Reconnecting passed');
} finally {
  tools?.close();
  browser.kill();
  for (const server of servers) server.kill('SIGINT');
  await sleep(1000);
  rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 500 });
}
