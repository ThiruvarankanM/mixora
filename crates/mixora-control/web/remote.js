"use strict";

const $ = (id) => document.getElementById(id);
let socket = null;
let show = null;
let nextId = 1;
let refreshing = false;

function connect() {
  const scheme = location.protocol === "https:" ? "wss" : "ws";
  socket = new WebSocket(`${scheme}://${location.host}/api/v1/ws`);
  socket.onopen = () => setStatus(true);
  socket.onclose = () => {
    setStatus(false);
    setTimeout(connect, 1000);
  };
  socket.onmessage = (message) => receive(JSON.parse(message.data));
}

function setStatus(online) {
  const status = $("status");
  status.textContent = online ? "Connected" : "Offline, retrying…";
  status.className = `status ${online ? "online" : "offline"}`;
}

function send(method, extra = {}) {
  if (socket?.readyState !== WebSocket.OPEN) return;
  socket.send(JSON.stringify({ id: nextId++, method, ...extra }));
}

function apply(action) {
  send("apply", { action });
}

function receive(message) {
  switch (message.type) {
    case "state":
      show = message.show;
      if (!$("tbar").matches(":active")) {
        $("tbar").value = Math.round((show.transition?.progress ?? 0) * 1000);
      }
      refreshing = false;
      render();
      break;
    case "event":
      if (["transition_completed", "transition_cancelled"].includes(message.event)) $("tbar").value = 0;
      // Events say what changed; reloading the state keeps this page simple and correct.
      if (!refreshing) {
        refreshing = true;
        send("get_state");
      }
      break;
    case "error":
      $("error").textContent = message.message;
      break;
    case "result":
      $("error").textContent = "";
      break;
  }
}

function renderOverlays() {
  const channels = $("channels");
  const overlays = show.overlays || [];
  $("overlays").hidden = !overlays.length;
  const active = overlays.filter((id) => id !== null).length;
  $("overlays").querySelector("summary").textContent = `Program overlays (${active} active)`;
  const sources = JSON.stringify(show.inputs.map(({id, name}) => [id, name]));
  if (channels.dataset.sources !== sources || channels.children.length !== overlays.length) {
    channels.replaceChildren();
    channels.dataset.sources = sources;
    overlays.forEach((_, index) => {
      const label = document.createElement("label");
      const channel = index + 1;
      const select = document.createElement("select");
      select.add(new Option("Off", ""));
      show.inputs.forEach(({id, name}) => select.add(new Option(name, String(id))));
      select.onchange = () => {
        const input = select.value === "" ? null : Number(select.value);
        select.value = show.overlays[index] ?? "";
        apply({action: "set_overlay", channel, input});
      };
      label.append(`Channel ${channel}`, select);
      channels.append(label);
    });
  }
  overlays.forEach((input, index) => {
    const select = channels.children[index].querySelector("select");
    select.value = input ?? "";
    select.classList.toggle("live", input !== null);
  });
}

function renderButtons(id, names, action) {
  const box = $(id);
  const key = JSON.stringify(names);
  if (box.dataset.names === key) return;
  box.dataset.names = key;
  box.hidden = !names.length;
  box.replaceChildren(...names.map((name) => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "take";
    button.textContent = name;
    button.onclick = () => apply({ action, name });
    return button;
  }));
}

function render() {
  renderButtons("scenes", show.scenes || [], "recall_scene");
  renderButtons("triggers", show.triggers || [], "run_trigger");
  $("streams").textContent = (show.destinations || [])
    .map((status, i) => "Destination " + (i + 1) + " " + status).join(" · ");
  renderOverlays();
  const list = $("inputs");
  list.replaceChildren();
  if (show.inputs.length === 0) {
    const empty = document.createElement("p");
    empty.className = "empty";
    empty.textContent = "No inputs yet.";
    list.append(empty);
    return;
  }
  show.inputs.forEach((input, index) => list.append(tile(input, index + 1)));
}

function tile(input, number) {
  const card = document.createElement("div");
  card.className = "input";
  if (input.id === show.preview) card.classList.add("preview");
  if (input.id === show.program) card.classList.add("program");

  const select = document.createElement("button");
  select.type = "button";
  select.className = "select";
  select.title = "Click: preview. Double-click: program.";
  select.onclick = () => apply({ action: "set_preview", input: input.id });
  select.ondblclick = () => apply({ action: "set_program", input: input.id });
  const label = document.createElement("span");
  label.className = "number";
  label.textContent = number;
  const name = document.createElement("span");
  name.className = "name";
  name.textContent = input.name;
  select.append(label, name);

  const mute = document.createElement("button");
  mute.type = "button";
  mute.className = `mute${input.audio.muted ? " on" : ""}`;
  mute.textContent = "M";
  mute.setAttribute("aria-pressed", String(input.audio.muted));
  mute.setAttribute("aria-label", `Mute ${input.name}`);
  mute.onclick = () =>
    apply({ action: "set_audio", input: input.id, audio: { ...input.audio, muted: !input.audio.muted } });
  card.append(select, mute);
  return card;
}

$("cut").onclick = () => apply({ action: "cut" });
$("auto").onclick = () =>
  apply({ action: "transition", kind: $("kind").value, duration_ms: Number($("duration").value) || 1000 });
$("tbar").oninput = (e) =>
  apply({ action: "set_transition_position", kind: $("kind").value, position: e.target.value / 1000 });

connect();
