"use strict";

const $ = (id) => document.getElementById(id);
let socket = null;
let show = null;
let nextId = 1;
let refreshing = false;
let role = "director";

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
    case "operators":
      role = message.you.role;
      document.body.dataset.role = role;
      $("operators").textContent = message.operators
        .map(({ name, role }) => (name ? `${name} (${role})` : role)).join(", ");
      if (show) render();
      break;
    case "event":
      if (message.event === "timer_ticked") {
        showTimer(message);
        break;
      }
      if (message.event === "rundown_ticked") {
        if (show?.rundown.item === message.item) show.rundown.seconds = message.seconds;
        if (show) showRundown();
        break;
      }
      if (message.event === "script_logged") break;
      if (message.event === "script_stopped" && message.error) {
        $("error").textContent = `${message.name}: ${message.error}`;
      }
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
  // One more than the show has, so there is always a free one.
  const overlays = [...show.overlays, null];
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

function renderButtons(id, buttons) {
  const box = $(id);
  const key = JSON.stringify(buttons);
  if (box.dataset.buttons === key) return;
  box.dataset.buttons = key;
  box.hidden = !buttons.length;
  box.replaceChildren(...buttons.map(({ name, action }) => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "take";
    button.textContent = name;
    button.onclick = () => apply(action);
    return button;
  }));
}

const named = (names, action) => (names || []).map((name) => ({ name, action: { action, name } }));

function transitionButtons() {
  return (show.transition_buttons || []).map(({ kind, duration_ms }) => ({
    name: kind.stinger
      ? `Stinger ${kind.stinger}`
      : `${kind[0].toUpperCase()}${kind.slice(1).replace("_", " ")} ${duration_ms / 1000} s`,
    action: { action: "transition", kind, duration_ms },
  }));
}

function rundownButtons() {
  const { items, item } = show.rundown;
  if (!items.length) return [];
  const next = items[item ?? 0];
  return [{
    name: !next ? "End rundown" : `${item === null ? "Start" : "Next"}: ${next.name}`,
    action: { action: "next_rundown_item" },
  }];
}

function showRundown() {
  const { items, item, seconds } = show.rundown;
  const running = items[item - 1];
  const planned = running?.duration_ms ? ` of ${clockFace(Math.floor(running.duration_ms / 1000))}` : "";
  $("rundown-now").textContent = running
    ? `${item} of ${items.length} · ${running.name} · ${clockFace(seconds)}${planned}` : "";
}

function render() {
  renderButtons("rundown", rundownButtons());
  showRundown();
  renderButtons("transitions", transitionButtons());
  renderButtons("scenes", named(show.scenes, "recall_scene"));
  renderButtons("triggers", named(show.triggers, "run_trigger"));
  renderButtons("scripts", show.scripts.map(({ name, running }) => ({
    name: running ? `Stop ${name}` : name,
    action: { action: running ? "stop_script" : "run_script", name },
  })));
  $("streams").textContent = (show.destinations || [])
    .map((status, i) => "Destination " + (i + 1) + " " + status).join(" · ");
  renderOverlays();
  const list = $("inputs");
  // Rebuilding the tiles would let go of a fader that is being moved.
  if (list.querySelector(".volume:active")) return;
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
  select.disabled = role !== "director";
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
  const volume = document.createElement("input");
  volume.type = "range";
  volume.className = "volume";
  Object.assign(volume, { min: -60, max: 12, step: 0.5, value: input.audio.gain_db });
  volume.setAttribute("aria-label", `Volume of ${input.name}`);
  volume.oninput = () => {
    const now = show.inputs.find(({ id }) => id === input.id);
    if (now) {
      const audio = { ...now.audio, gain_db: Number(volume.value) };
      apply({ action: "set_audio", input: input.id, audio });
    }
  };
  volume.onchange = () => send("get_state");
  const sound = document.createElement("div");
  sound.className = "sound";
  sound.append(volume, mute);
  const timer = (show.timers || []).find((timer) => timer.input === input.id);
  // A title makes no sound, so its timer takes the mute button's place.
  card.append(select, timer ? timerControls(timer, input.name) : sound);
  return card;
}

const clockFace = (seconds) =>
  `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;

// Only the text changes: rebuilding the tiles every second would lose clicks.
function showTimer({ input, seconds }) {
  const timer = show?.timers?.find((timer) => timer.input === input);
  if (timer) timer.seconds = seconds;
  const text = $(`timer-${input}`);
  if (text) text.textContent = clockFace(seconds);
}

function timerControls({ input, running, seconds }, name) {
  const box = document.createElement("div");
  box.className = "timer graphics";
  const text = document.createElement("span");
  text.id = `timer-${input}`;
  text.textContent = clockFace(seconds);
  const button = (label, action) => {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = label;
    button.setAttribute("aria-label", `${label} ${name}`);
    button.onclick = () => apply({ action, input });
    return button;
  };
  box.append(
    text,
    running ? button("Stop", "stop_timer") : button("Start", "start_timer"),
    button("Reset", "reset_timer"),
  );
  return box;
}

$("cut").onclick = () => apply({ action: "cut" });
$("auto").onclick = () =>
  apply({ action: "transition", kind: $("kind").value, duration_ms: Number($("duration").value) || 1000 });
$("tbar").oninput = (e) =>
  apply({ action: "set_transition_position", kind: $("kind").value, position: e.target.value / 1000 });

connect();
