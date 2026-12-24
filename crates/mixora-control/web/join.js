'use strict';

const key = location.pathname.split('/').pop();
const $ = (id) => document.getElementById(id);
const RETRY_MS = 3000;
const LOOK_MS = 1000;
const PLACES = {
  waiting: 'You are in the waiting room. You can see and hear the show, but nobody hears you yet.',
  in_show: 'You are in the show. Others can hear you.',
  on_air: 'You are on air.',
};

let media = null;
let peer = null;
let place = null;
let joined = false;
let attempt = 0;
let timer = null;
let awake = null;
let connected = false;
let room = null;
let shown = '';

function say(text) {
  $('status').textContent = text;
}

function sayPlace() {
  document.body.classList.toggle('on-air', connected && room?.place === 'on_air');
  if (connected) say(PLACES[room?.place] ?? 'You are connected.');
}

function show() {
  document.body.classList.toggle('live', joined);
  $('show').hidden = !joined;
  $('show').muted = $('sound').getAttribute('aria-pressed') !== 'true';
  $('sound').textContent = `Show sound ${$('show').muted ? 'off' : 'on'}`;
  $('join').textContent = joined ? 'Leave' : 'Join';
  $('join').disabled = !media;
  for (const [id, name, kind] of [['camera', 'Camera', 'video'], ['microphone', 'Microphone', 'audio']]) {
    const track = media?.getTracks().find((t) => t.kind === kind);
    const on = $(id).getAttribute('aria-pressed') === 'true';
    if (track) track.enabled = on;
    $(id).disabled = !track;
    $(id).textContent = `${name} ${on ? 'on' : 'off'}`;
  }
}

async function open() {
  const pick = (id) => ($(id).value ? { deviceId: { exact: $(id).value } } : {});
  const video = { ...pick('cameras'), width: { ideal: 1280 }, height: { ideal: 720 }, frameRate: { ideal: 30 } };
  const audio = { ...pick('microphones'), echoCancellation: true };
  // A phone's camera must be closed before its other one opens.
  media?.getTracks().forEach((track) => track.stop());
  try {
    media = await navigator.mediaDevices.getUserMedia({ video, audio });
  } catch (error) {
    media = await navigator.mediaDevices.getUserMedia({ audio }).catch(() => null);
    say(media
      ? 'No camera could be opened. You can join with sound only.'
      : `The camera and microphone could not be opened: ${error.message}`);
    if (!media) return show();
  }
  $('preview').srcObject = media;
  await list();
  for (const sender of peer?.getSenders() ?? []) {
    const track = media.getTracks().find((t) => t.kind === sender.track?.kind);
    if (track) await sender.replaceTrack(track);
  }
  show();
}

async function list() {
  const devices = await navigator.mediaDevices.enumerateDevices();
  for (const [id, kind] of [['cameras', 'videoinput'], ['microphones', 'audioinput']]) {
    const used = media.getTracks().find((t) => `${t.kind}input` === kind)?.getSettings().deviceId;
    $(id).replaceChildren(...devices.filter((d) => d.kind === kind)
      .map((d) => new Option(d.label || kind, d.deviceId, false, d.deviceId === used)));
  }
}

function close() {
  clearTimeout(timer);
  attempt += 1;
  connected = false;
  sayPlace();
  peer?.close();
  peer = null;
}

function stop(text) {
  close();
  joined = false;
  place = null;
  awake?.release();
  awake = null;
  say(text);
  show();
}

function retry(text) {
  close();
  say(`${text} Trying again…`);
  timer = setTimeout(connect, RETRY_MS);
}

async function connect() {
  close();
  const mine = attempt;
  const connection = new RTCPeerConnection();
  peer = connection;
  for (const track of media.getTracks()) {
    const bitrate = track.kind === 'video' ? 4_000_000 : 128_000;
    connection.addTransceiver(track, {
      direction: 'sendrecv',
      streams: [media],
      sendEncodings: [{ maxBitrate: bitrate }],
    });
  }
  if (!media.getVideoTracks().length) connection.addTransceiver('video', { direction: 'recvonly' });
  $('show').srcObject = new MediaStream(connection.getReceivers().map((r) => r.track));
  $('show').play().catch(() => {});
  connection.onconnectionstatechange = () => {
    if (mine !== attempt) return;
    const state = connection.connectionState;
    if (state === 'connected') {
      clearTimeout(timer);
      connected = true;
      sayPlace();
    } else if (state === 'failed' || state === 'closed') {
      retry('The connection was lost.');
    } else if (state === 'disconnected') {
      timer = setTimeout(() => retry('The connection was lost.'), RETRY_MS);
    }
  };
  try {
    await connection.setLocalDescription();
    const headers = { 'Content-Type': 'application/sdp' };
    if (place) headers['Mixora-Again'] = place.split('/').pop();
    const response = await fetch(`/whip/${key}`, {
      method: 'POST', headers, body: connection.localDescription.sdp,
    });
    const text = await response.text();
    if (mine !== attempt) {
      if (response.ok) fetch(response.headers.get('Location'), { method: 'DELETE' });
      return;
    }
    if (response.status === 409) return stop('Someone else joined with this link.');
    // The show may be reopening, so a guest who was in it keeps trying.
    if (response.status === 404 && !place) return stop('This link is not in use. Ask for a new one.');
    if (!response.ok) return retry(text || 'The show did not answer.');
    place = response.headers.get('Location');
    await connection.setRemoteDescription({ type: 'answer', sdp: text });
    // The connection still counts as connected after the show ends it.
    const { transport } = connection.getSenders()[0];
    transport.onstatechange = () => {
      if (mine === attempt && transport.state === 'closed') retry('The connection was lost.');
    };
    timer = setTimeout(() => retry('The connection took too long.'), 15000);
  } catch (error) {
    if (mine === attempt) retry('The show cannot be reached.');
  }
}

function leave() {
  if (place) fetch(place, { method: 'DELETE', keepalive: true }).catch(() => {});
}

async function look() {
  try {
    const response = await fetch(`/room/${key}`);
    if (response.ok) {
      const before = room?.place;
      room = await response.json();
      if (room.place !== before) sayPlace();
      listMessages();
    }
  } catch {
    // The show may be reopening.
  }
  setTimeout(look, LOOK_MS);
}

function listMessages() {
  const { messages } = room;
  const now = JSON.stringify(messages);
  if (now === shown) return;
  shown = now;
  $('messages').replaceChildren(...messages.map(({ from, text }) => {
    const item = document.createElement('li');
    const name = document.createElement('b');
    name.textContent = from === 'guest' ? 'You' : 'Producer';
    item.className = from;
    item.append(name, ` ${text}`);
    return item;
  }));
  $('messages').scrollTop = $('messages').scrollHeight;
}

async function write(event) {
  event.preventDefault();
  const text = $('text').value;
  if (!text.trim()) return;
  $('send').disabled = true;
  const response = await fetch(`/room/${key}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ text }),
  }).catch(() => null);
  if (response?.ok && $('text').value === text) $('text').value = '';
  $('unsent').textContent = response?.ok ? '' : 'The message was not sent. Try again.';
  setTimeout(() => { $('send').disabled = false; }, 600);
}

async function stayAwake() {
  if (joined && document.visibilityState === 'visible') {
    awake = await navigator.wakeLock?.request('screen').catch(() => null);
  }
}

$('join').onclick = () => {
  if (joined) {
    leave();
    return stop('You left the show.');
  }
  joined = true;
  say('Joining…');
  show();
  stayAwake();
  connect();
};
for (const id of ['camera', 'microphone', 'sound']) {
  $(id).onclick = () => {
    $(id).setAttribute('aria-pressed', String($(id).getAttribute('aria-pressed') !== 'true'));
    show();
  };
}
$('cameras').onchange = open;
$('microphones').onchange = open;
document.addEventListener('visibilitychange', stayAwake);
addEventListener('pagehide', leave);
$('write').onsubmit = write;
look();

if (navigator.mediaDevices) {
  say('Allow your browser to use the camera and microphone.');
  open().then(() => media?.getVideoTracks().length && say('Ready to join.'));
} else {
  say('This browser cannot use the camera on this page. Open the link with https://.');
}
