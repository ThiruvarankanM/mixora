"use strict";

const $ = (id) => document.getElementById(id);
const SILENCE = 5000;
let show = null;
let socket = null;
let heard = 0;

function connect() {
  const scheme = location.protocol === "https:" ? "wss" : "ws";
  const opened = new WebSocket(`${scheme}://${location.host}/api/v1/ws`);
  socket = opened;
  heard = Date.now();
  opened.onclose = () => {
    if (socket === opened) lost();
  };
  opened.onmessage = ({ data }) => {
    if (socket !== opened) return;
    heard = Date.now();
    receive(JSON.parse(data));
  };
}

function lost() {
  socket = null;
  show = null;
  render();
  setTimeout(connect, 1000);
}

function receive(message) {
  if (message.type === "state") {
    show = message.show;
    list();
  } else if (message.event === "tally_changed" && show) {
    show.tally = message;
  }
  render();
}

// Rebuilding the list would close it while someone is choosing.
function list() {
  const names = JSON.stringify(show.inputs.map(({ id, name }) => [id, name]));
  if ($("input").dataset.names === names) return;
  $("input").dataset.names = names;
  const options = show.inputs.map(({ id, name }, i) => new Option(`${i + 1} ${name}`, id));
  $("input").replaceChildren(new Option("Choose an input", ""), ...options);
}

function render() {
  const input = Number(location.hash.slice(1));
  const known = show?.inputs.some(({ id }) => id === input);
  let [light, text] = ["", "Off"];
  if (!show) [light, text] = ["offline", "No connection"];
  else if (!known) text = "Choose an input";
  else if (show.tally.program.includes(input)) [light, text] = ["program", "On air"];
  else if (show.tally.preview.includes(input)) [light, text] = ["preview", "Next"];
  document.body.className = light;
  if ($("light").textContent !== text) $("light").textContent = text;
  if (show) $("input").value = known ? input : "";
}

// The address keeps the choice, so reloading or a bookmark comes back to the same input.
$("input").onchange = () => location.replace(`#${$("input").value}`);
window.onhashchange = render;

// Asking every second shows when a phone has lost its network, which closes nothing.
setInterval(() => {
  if (socket?.readyState === WebSocket.OPEN) socket.send('{"method":"get_state"}');
  if (socket && Date.now() - heard > SILENCE) {
    const silent = socket;
    lost();
    silent.close();
  }
}, 1000);

connect();
