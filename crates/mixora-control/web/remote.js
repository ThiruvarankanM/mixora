"use strict";

const $ = (id) => document.getElementById(id);
let socket = null;
let show = null;
let nextId = 1;
let refreshing = false;
let pressing = false;
let role = "director";
let saving = null;
// Why inputs failed, by id. The reason is only known when it happened while this page was open.
const failures = new Map();

function connect() {
  const scheme = location.protocol === "https:" ? "wss" : "ws";
  socket = new WebSocket(`${scheme}://${location.host}/api/v1/ws`);
  socket.onopen = () => {
    setStatus(true);
    send("get_diagnostics");
  };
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
  if (socket?.readyState !== WebSocket.OPEN) return null;
  const id = nextId++;
  socket.send(JSON.stringify({ id, method, ...extra }));
  return id;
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
    case "diagnostics": {
      const failed = message.data.failed_inputs;
      for (const id of failures.keys()) if (!failed.includes(id)) failures.delete(id);
      for (const id of failed) if (!failures.has(id)) failures.set(id, "");
      if (show) render();
      break;
    }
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
      if (message.event === "replay_ticked") {
        moveReplay(message);
        break;
      }
      if (message.event === "script_logged") break;
      if (message.event === "script_stopped" && message.error) {
        $("error").textContent = `${message.name}: ${message.error}`;
      }
      if (message.event === "input_failed") failures.set(message.input, message.error);
      if (message.event === "input_recovered") failures.delete(message.input);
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
      if (message.id === saving) $("saved").textContent = "Saved";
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
  box.replaceChildren(...buttons.map(({ name, action, on }) => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "take";
    button.textContent = name;
    if (on !== undefined) button.setAttribute("aria-pressed", String(on));
    button.onclick = () => apply(action);
    return button;
  }));
}

const named = (names, action) => (names || []).map((name) => ({ name, action: { action, name } }));

function transitionName(kind, duration_ms) {
  if (kind.stinger) return `Stinger ${kind.stinger}`;
  const name = kind.custom
    ? `Custom ${kind.custom}` : `${kind[0].toUpperCase()}${kind.slice(1).replace("_", " ")}`;
  return `${name} ${duration_ms / 1000} s`;
}

function transitionButtons() {
  return (show.transition_buttons || []).map(({ kind, duration_ms }) => ({
    name: transitionName(kind, duration_ms),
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

function fillSelect(select, options) {
  const key = JSON.stringify(options);
  if (select.dataset.options === key) return;
  const chosen = select.value;
  select.dataset.options = key;
  select.replaceChildren(...options.map(([name, value]) => new Option(name, value)));
  if (options.some(([, value]) => String(value) === chosen)) select.value = chosen;
}

const replayInput = () => Number($("replay-input").value);
const replayPlayer = () => show?.instant_replay.players[$("replay-input").value];

function moveReplay({ length_ms, positions }) {
  if (!show) return;
  show.instant_replay.length_ms = length_ms;
  for (const { input, position_ms } of positions) {
    const player = show.instant_replay.players[input];
    if (player) player.position_ms = position_ms;
  }
  showReplayTime();
}

function showReplayTime() {
  const { length_ms } = show.instant_replay;
  const position = replayPlayer()?.position_ms ?? 0;
  const face = (ms) => clockFace(Math.floor(ms / 1000));
  $("replay-time").textContent = `${face(position)} of ${face(length_ms)}`;
  const slider = $("replay-position");
  if (slider.matches(":active")) return;
  slider.max = length_ms;
  slider.value = position;
}

function renderReplayCameras({ recording, cameras }) {
  const box = $("replay-cameras");
  const inputs = show.inputs.filter(({ source }) => source.type !== "replay")
    .map(({ id, name }) => [id, name]);
  const key = JSON.stringify([inputs, recording, cameras]);
  if (box.dataset.key === key) return;
  box.dataset.key = key;
  const ticked = recording ? cameras.map(({ input }) => input) : tickedCameras();
  box.replaceChildren(...inputs.map(([id, name]) => {
    const label = document.createElement("label");
    const tick = document.createElement("input");
    Object.assign(tick, { type: "checkbox", value: id, checked: ticked.includes(id), disabled: recording });
    label.append(tick, name);
    return label;
  }));
}

const tickedCameras = () =>
  [...$("replay-cameras").querySelectorAll(":checked")].map(({ value }) => Number(value));

function angleButtons(cameras, player) {
  const input = replayInput();
  const names = cameras.map((camera, index) =>
    [show.inputs.find(({ id }) => id === camera.input)?.name ?? `Camera ${index + 1}`, [index + 1]]);
  if (cameras.length > 1) names.push(["1 + 2", [1, 2]]);
  if (cameras.length > 2) names.push(["Quad", cameras.slice(0, 4).map((_, index) => index + 1)]);
  return names.map(([name, angles]) => ({
    name,
    on: String(player.angles) === String(angles),
    action: { action: "set_replay_angles", input, angles },
  }));
}

function renderReplay() {
  const replay = show.instant_replay;
  const { recording, folder, cameras, failed, marked_ms, moments } = replay;
  renderReplayCameras(replay);
  $("replay-record").querySelector("button").textContent = recording ? "Stop recording" : "Start recording";
  $("replay-folder").disabled = recording;
  $("replay").querySelector("summary").textContent = [
    "Instant replay",
    recording && `recording ${cameras.length} in ${folder}`,
    ...failed.map((camera) => `camera ${camera} is no longer recorded`),
  ].filter(Boolean).join(" · ");
  fillSelect($("replay-input"), show.inputs
    .filter(({ source }) => source.type === "replay").map(({ id, name }) => [name, id]));
  const player = replayPlayer();
  const input = replayInput();
  const ready = player && cameras.length > 0;
  $("replay-position").disabled = $("replay-speed").disabled = !ready;
  if (player) $("replay-speed").value = player.speed;
  showReplayTime();
  const step = (name, frames) => ({ name, action: { action: "step_replay", input, frames } });
  renderButtons("replay-play", ready ? [
    step("Frame back", -1),
    {
      name: player.playing ? "Pause" : "Play",
      action: { action: "set_replay_playing", input, playing: !player.playing },
    },
    step("Frame on", 1),
    { name: "Follow live", on: player.live, action: { action: "follow_replay", input } },
  ] : []);
  renderButtons("replay-angles", ready ? angleButtons(cameras, player) : []);
  renderButtons("replay-marks", ready ? [
    ...[5, 10, 20].map((seconds) => ({
      name: `Last ${seconds} s`, action: { action: "add_replay_event", seconds, input },
    })),
    { name: "Mark in", action: { action: "mark_replay_in", input } },
    ...(marked_ms === null ? [] : [{ name: "Mark out", action: { action: "mark_replay_out", input } }]),
  ] : []);
  renderButtons("replay-moments", ready ? moments.map(({ id, note, start_ms }) => ({
    name: `Play ${id} · ${note || clockFace(Math.floor(start_ms / 1000))}`,
    on: player.event === id,
    action: { action: "play_replay_events", input, events: [id] },
  })) : []);
}

function render() {
  renderReplay();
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
  renderSetup();
  const list = $("inputs");
  // Rebuilding the tiles would lose a click and let go of a fader that is being moved.
  if (pressing) return;
  const focused = focusedControl();
  list.replaceChildren();
  if (show.inputs.length === 0) {
    const empty = document.createElement("p");
    empty.className = "empty";
    empty.textContent = "No inputs yet.";
    list.append(empty);
    return;
  }
  show.inputs.forEach((input, index) => list.append(tile(input, index + 1)));
  if (focused) focusAgain(focused);
}

const controlsOf = (card) => [...card.querySelectorAll("button, input")];

function focusedControl() {
  const control = document.activeElement;
  const card = control.closest(".input");
  return card && { input: card.dataset.input, label: control.ariaLabel, place: controlsOf(card).indexOf(control) };
}

function focusAgain({ input, label, place }) {
  const card = document.querySelector(`.input[data-input="${input}"]`);
  if (!card) return;
  const controls = controlsOf(card);
  // Play becomes Pause in the same place.
  const same = controls.find((control) => control.ariaLabel === label) ?? controls[place];
  same?.focus({ preventScroll: true });
}

function tile(input, number) {
  const card = document.createElement("div");
  card.className = "input";
  card.dataset.input = input.id;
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
  const sound = document.createElement("div");
  sound.className = "sound";
  sound.append(volume, mute);
  const timer = (show.timers || []).find((timer) => timer.input === input.id);
  // A title makes no sound, so its timer takes the mute button's place.
  card.append(select);
  if (input.source.playback) card.append(playControls(input));
  if (input.source.type === "pdf") card.append(tileRow("direct", ...stepButtons(input)));
  if (failures.has(input.id)) card.append(failure(input));
  card.append(timer ? timerControls(timer, input.name) : sound);
  return card;
}

function tileButton(label, name, onclick) {
  const button = document.createElement("button");
  button.type = "button";
  button.textContent = label;
  button.setAttribute("aria-label", `${label} ${name}`);
  button.onclick = onclick;
  return button;
}

function tileRow(className, ...content) {
  const row = document.createElement("div");
  row.className = `row ${className}`;
  row.append(...content);
  return row;
}

function playControls({ id, name, source }) {
  const { playing, looping } = source.playback;
  const set = (change) =>
    apply({ action: "set_playback", input: id, playback: { ...source.playback, ...change } });
  const loop = tileButton("Loop", name, () => set({ looping: !looping }));
  loop.setAttribute("aria-pressed", String(looping));
  const row = tileRow("direct",
    tileButton(playing ? "Pause" : "Play", name, () => set({ playing: !playing })),
    tileButton("Start again", name, () => apply({ action: "seek", input: id, position_ms: 0 })),
    loop);
  if (source.type === "playlist") row.append(...stepButtons({ id, name }));
  return row;
}

function stepButtons({ id, name }) {
  return [["Previous", "previous_item"], ["Next", "next_item"]]
    .map(([label, action]) => tileButton(label, name, () => apply({ action, input: id })));
}

function failure({ id, name }) {
  const retry = tileButton("Source error · Retry", name, () => apply({ action: "retry_input", input: id }));
  retry.title = failures.get(id);
  return tileRow("direct failure", retry);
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
  const text = document.createElement("span");
  text.id = `timer-${input}`;
  text.textContent = clockFace(seconds);
  const button = (label, action) => tileButton(label, name, () => apply({ action, input }));
  return tileRow("graphics", text,
    running ? button("Stop", "stop_timer") : button("Start", "start_timer"),
    button("Reset", "reset_timer"),
  );
}

$("inputs").onpointerdown = () => {
  pressing = true;
};
// The click itself comes right after the release.
const released = () => setTimeout(() => {
  if (!pressing) return;
  pressing = false;
  if (show) render();
});
addEventListener("pointerup", released);
addEventListener("pointercancel", released);

$("cut").onclick = () => apply({ action: "cut" });
$("auto").onclick = () =>
  apply({ action: "transition", kind: $("kind").value, duration_ms: Number($("duration").value) || 1000 });
$("tbar").oninput = (e) =>
  apply({ action: "set_transition_position", kind: $("kind").value, position: e.target.value / 1000 });

const fileName = (path) => path.split(/[\\/]/).pop();

function source(type, place) {
  if (type === "test_pattern") return { type, pattern: "color_bars" };
  return ["stream", "browser"].includes(type) ? { type, url: place } : { type, path: place };
}

function chooseKind() {
  const type = $("add-kind").value;
  const address = ["stream", "browser"].includes(type);
  $("add-hint").textContent = address ? "Address" : "File on the computer that runs Mixora";
  $("add-place").disabled = type === "test_pattern";
}

function renderSetup() {
  fillSelect($("remove-input"), [
    ["Choose an input", ""],
    ...show.inputs.map(({ id, name }, index) => [`${index + 1} ${name}`, id]),
  ]);
  const recording = show.recording !== null;
  $("record").querySelector("button").textContent = recording ? "Stop recording" : "Record";
  $("record-path").disabled = recording;
  if (recording) $("record-path").value = show.recording;
  const streaming = show.streaming > 0;
  $("stream").querySelector("button").textContent = streaming ? "Stop streaming" : "Stream";
  $("stream-to").disabled = streaming;
  const { width, height } = show.format;
  $("program").style.aspectRatio = `${width} / ${height}`;
}

function onSubmit(id, action) {
  $(id).onsubmit = (event) => {
    event.preventDefault();
    action();
  };
}

$("add-kind").onchange = chooseKind;
onSubmit("add", () => {
  const type = $("add-kind").value;
  const place = $("add-place").value.trim();
  const kind = $("add-kind").selectedOptions[0].text;
  const name = $("add-name").value.trim() || (type === "test_pattern" ? kind : fileName(place) || place);
  apply({ action: "add_input", name, source: source(type, place) });
  $("add-place").value = $("add-name").value = "";
});
onSubmit("remove", () => apply({ action: "remove_input", input: Number($("remove-input").value) }));
onSubmit("replay-record", () => {
  if (show.instant_replay.recording) return apply({ action: "stop_instant_replay" });
  // A folder of its own for each recording, as Mixora never writes over an earlier one.
  const time = new Date().toISOString().slice(0, 19).replace(/[T:]/g, "-");
  apply({
    action: "start_instant_replay",
    folder: `${$("replay-folder").value.trim()}/${time}`,
    cameras: tickedCameras().map((input) => ({ input })),
  });
});
$("replay-add").onclick = () =>
  apply({ action: "add_input", name: "Replay", source: { type: "replay", angles: [1] } });
$("replay-input").onchange = () => renderReplay();
$("replay-speed").onchange = () =>
  apply({ action: "set_replay_speed", input: replayInput(), speed: Number($("replay-speed").value) });
$("replay-position").oninput = () =>
  apply({ action: "seek", input: replayInput(), position_ms: Number($("replay-position").value) });
onSubmit("record", () =>
  apply(show.recording === null
    ? { action: "start_recording", path: $("record-path").value.trim() }
    : { action: "stop_recording" }));
onSubmit("stream", () => {
  const lines = $("stream-to").value.split("\n").map((line) => line.trim());
  apply(show.streaming === 0
    ? { action: "start_streaming", destinations: lines.filter(Boolean) }
    : { action: "stop_streaming" });
});
$("save").onclick = () => {
  $("saved").textContent = "";
  saving = send("save_show");
};

// The next picture is asked for only after the last one came, so a slow network is not flooded.
function watchProgram() {
  const picture = $("program");
  const again = (delay) => setTimeout(() => {
    if (document.hidden) again(1000);
    else picture.src = `/api/v1/program.jpg?${Date.now()}`;
  }, delay);
  picture.onload = () => again(200);
  picture.onerror = () => again(2000);
  again(0);
}

chooseKind();
connect();
watchProgram();
