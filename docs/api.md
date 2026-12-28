# API

Mixora is controlled over a WebSocket, single [HTTP requests](#http) or
plain [TCP](#tcp).
Anything a button in the app can do, the API can do, because both send the same
[actions](adr/0003-actions-and-events.md).

- URL: `ws://<host>:8088/api/v1/ws`
- Messages are JSON text frames.
- `mixora-server` listens on `127.0.0.1:8088`. To allow other machines, pass
  `--listen 0.0.0.0:8088` and set a password in `MIXORA_PASSWORD` (or
  `--password`, which other users on the machine can see). The server refuses
  to listen beyond the machine without one.
- With a password, every request needs it: HTTP Basic auth with any user name
  (browsers ask for it), or `Authorization: Bearer <password>`. Anything else
  gets HTTP 401. With [`--users`](how-to/operators.md), Basic auth with a person's name
  gives them their role. The connection is not encrypted, so put a TLS proxy in front
  when the network is not trusted.
- Browsers may only connect from a page served by Mixora itself. Requests whose
  `Origin` does not match the `Host` are refused with HTTP 403. Clients that
  are not browsers (Companion, scripts) send no `Origin` and are allowed.

## Browser remote

Open `http://<host>:8088/` on any phone, tablet or laptop. Click an input to
put it in preview, double-click to take it to program, and use Cut, Auto or
the T-bar. The fader sets an input's volume and the **M** button mutes it. Expand **Program overlays** and select an input for a channel.
Choose **Off** to remove that layer. A red border indicates an active channel.
**Set up the show** adds and removes inputs, records, streams and saves.
The page uses this same API.

## HTTP

For scripts and devices that send one command at a time:

| Request | Answer |
|---|---|
| `POST /api/v1/actions` with one [action](#actions) as the JSON body | A [`result`](#result-and-error) with its events |
| `GET /api/v1/state` | The [`state`](#state) message |
| `GET /api/v1/diagnostics` | The [diagnostics](#timing-diagnostics) message |
| `GET /api/v1/meters` | The [meters](#audio-meters) message |
| `GET /api/v1/scopes` | The [scopes](#scopes) message |
| `GET /api/v1/plugins` | The [plugins](#plugins) message |
| `GET /api/v1/program.jpg` | The Program picture as it is now, 512x288 |

```sh
curl http://127.0.0.1:8088/api/v1/actions -d '{"action":"cut"}'
```

Success is HTTP 200. An `error` message comes with 400 when the body is not a valid
action, 403 when your role may not do it, 409 when the show refuses it, and 503 when the engine has stopped. With a
password, add `-u :<password>`. Use the WebSocket to follow events.

## TCP

For control systems without WebSocket support. Start `mixora-server` or
`mixora --listen …` with `--listen-tcp 127.0.0.1:8089`, then connect to that port.

- The messages are the WebSocket's, one JSON object per line, up to 1 MiB each.
- With a password, the first line must be `{"method":"login","password":"…"}`, within
  ten seconds. A person from `--users` adds `"user":"…"`. The `state` message follows.
- A line that is not a JSON object closes the connection.
- Listening beyond this machine needs a password. The connection is not encrypted.

```sh
echo '{"method":"apply","action":{"action":"cut"}}' | nc 127.0.0.1 8089
```

## vMix-compatible API

`GET /api/?Function=…` and `--listen-compat 127.0.0.1:8099` answer in the format of
vMix's published APIs. See [Use a controller made for vMix](how-to/controllers.md).

## Timing diagnostics

Send {"method":"get_diagnostics","id":9} for a diagnostics reply with matching id.
The data object includes rendered and dropped frame slots, failed_inputs,
failed_buses (buses whose sound device does not work) and
per-player sources. Received counts each decoded sample once. Replaced
counts samples superseded before display. Age is in milliseconds.
File playback decodes up to four pictures ahead and shows the newest one due at
each Program deadline. The late field counts file pictures decoded more than
33.3 ms after they were due, excluding any a decoder skipped to catch up. It is
null for other source types. Looping clips restart without a gap. Size is the
width and height of the newest picture, or null before the first one.
The guests list has one entry for each guest who is in the show, updated every second:

| Field | Meaning |
|---|---|
| `input` | The guest's input |
| `round_trip_ms` | Time for data to reach the guest and come back, or null |
| `receiving_kbps`, `sending_kbps` | Data from and to the guest, in kilobits per second |
| `lost_receiving`, `lost_sending` | Lost part of that data, from 0 to 1, or null |

The omt list has one entry for each open OMT output:

| Field | Meaning |
|---|---|
| `feed` | What it shows, as in `set_omt_output` |
| `port` | The TCP port other programs connect to |
| `viewers` | How many programs receive its picture |
| `missed` | Frames a program was too slow to take |
| `preview`, `program` | Whether a program that receives it has it up next or on air |

The media_mean_us and media_max_us fields cover composition preparation, media
polling and texture uploads. The render_mean_us and render_max_us fields cover
render submission, readback waits and output delivery. All four are cumulative
since the current engine run began and exclude frame pacing and command handling.
The missed_slots counters sum to dropped. They identify when skipped slots
expired, including slots already lost on wake, then commands (including output
cleanup), media preparation, and render (including output delivery and show
advancement). A thread can be descheduled during any of these phases.
Active recording and streaming outputs report the raw input_format (RGBA or NV12), selected GStreamer video_factory,
queue depth and capacity, submitted
frames and skipped frames: those that never reached the encoder and those it dropped
by itself. Audio and video
times are the latest ingress timestamps. Queue capacity scales with the frame
rate and frame size. Streaming and RGBA recording target 200 ms with a
12-frame limit. NV12 file recording targets 500 ms with a 30-frame limit.
Each ingress queue retains up to 96 MiB of raw pixels, with a minimum of
one frame even when larger than the memory target. Positive skew_ms means audio is ahead.
Missing timestamps return null. Verify muxed files and receiver timing separately.

## Saving the show

Send `{"method":"save_show","id":9}` to write the show to the `--show` file of
`mixora-server`. The reply is a [`result`](#result-and-error) without events. It is an error
without such a file, in the app, and for anyone but a director.

## Audio meters

Send `{"method":"get_meters","id":9}` for a `meters` reply with the same id. Its `data` has
a list of `inputs` and one of `buses`, each with `peak_db` and `rms_db` after the fader,
from -96. Buses also have their loudness by EBU R128, updated ten times a second:

| Field | Meaning |
|---|---|
| `momentary`, `short_term` | Over the last 0.4 and 3 seconds, in LUFS |
| `integrated` | Since the last `reset_loudness`, without the quiet parts, in LUFS |
| `range` | Between the quiet and loud parts since then, in LU |
| `true_peak_db` | The highest peak since then, in dBTP |

A value is null while nothing was heard. A bus other than the master is measured from
when it is first used.

## Scopes

Send `{"method":"get_scopes","id":9}` for a `scopes` reply with the same id. It measures
147,456 points of the last Program frame by BT.709. Its `data` has:

| Field | Meaning |
|---|---|
| `histogram` | `luma`, `red`, `green` and `blue`: how many points have each level from 0 to 255 |
| `waveform` | For 64 columns from left to right, the darkest and brightest level |
| `color` | The mean `cb` and `cr`, each from -0.5 to 0.5; both are 0 for a grey picture |

## Plugins

Send `{"method":"get_plugins","id":9}` for a `plugins` reply with the same id. It lists the
[plugins](how-to/plugins.md) on the computer that runs Mixora, or in the folder given to
`mixora-server --plugins`:

| Field | Meaning |
|---|---|
| `plugins` | Each plugin's `id`, `name`, `version`, `author`, `description`, `update` address if it has one, and its parts |
| `broken` | The `folder` and `error` of each plugin that cannot be used |

Use a part by sending an ordinary action:

| Part | Action |
|---|---|
| `inputs` | `add_input` with the `name` and `source` |
| `transitions` | `set_custom_transition` with the whole entry as `transition` |
| `effects` | `set_effect` with the whole entry as `effect` |
| `scripts` | `set_script` with the whole entry as `script` |
| `outputs` | `start_streaming` to the `address`, with your key in place of `{key}` |
| `panels` | The control's own actions, with an input id in place of `"{input}"` and the slider's number in place of `"{value}"` |

A director can also change what is installed. The reply is a `plugins` list with the change, or an
error:

| Request | Meaning |
|---|---|
| `{"method":"install_plugin","from":"/home/ada/pack.zip","id":9}` | Installs a zip file on that computer, or from an `https://` address. It replaces a plugin with the same id |
| `{"method":"update_plugin","plugin":"church-pack","id":9}` | Gets the version at the plugin's `update` address |
| `{"method":"remove_plugin","plugin":"church-pack","id":9}` | Deletes the plugin. A broken one goes by its `folder` |

A connection waits while it downloads, for up to two minutes, so use one of its own for this.

## Server messages

Every server message has a `type`.

### `state`

Sent on connect, in reply to `get_state`, and when a client falls more than
1024 events behind (instead of the missed events).

```json
{
  "type": "state",
  "protocol": 1,
  "show": {
    "format": { "width": 1920, "height": 1080, "frame_rate": { "num": 60, "den": 1 } },
    "inputs": [
      {
        "id": 1,
        "name": "Cam 1",
        "source": { "type": "color", "color": [255, 0, 0, 255] },
        "transform": { "x": 0.0, "y": 0.0, "scale": 1.0, "rotation": 0.0,
                       "crop": { "left": 0.0, "top": 0.0, "right": 1.0, "bottom": 1.0 } },
        "audio": { "gain_db": 0.0, "muted": false, "solo": false,
                   "follow_video": false, "delay_ms": 0,
                   "eq": { "low_db": 0.0, "mid_db": 0.0, "high_db": 0.0 },
                   "gate_db": null, "compressor": null, "buses": ["master"] }
      }
    ],
    "preview": null,
    "program": 1,
    "tally": { "program": [1], "preview": [] },
    "transition": null,
    "recording": null,
    "input_recordings": [],
    "streaming": 0,
    "replay_seconds": 0
  }
}
```

The destinations array follows the configured URL order. Each entry starts as
`connecting`, becomes `transmitting` after the sink reports outbound bytes and
a media sample, and becomes `failed` on a destination error. This describes
local sink activity. Playback at the receiving end requires receiver verification.
On reconnect, use the snapshot to recover failures. The streaming count includes
all configured destinations until the stream stops.

Recording IDs increase within a show. A stopped recording can still be writing
its trailer. Wait for recording_finalized before using the file. Snapshots carry
the active recording_id, pending finalizing paths keyed by ID and last_recording.
On reconnect, read `recording_results` for the last 32 completed Program and
input recordings, including failures, newest completion first. Match by
`recording_id` because files may finish out of order. Each entry has the
same fields as the `recording_finalized` result. The list resets with the show
and is not a permanent recording log.
A different path can start while a file closes.

`guest_messages` has the last 100 messages with each guest by input, each with `id`, `from`
and `text`. Inputs without messages are left out.

`scripts` lists each script's `name` and `language`, and of its latest run `running`, `error` and
`log`, the last 100 lines.

The `effect` of an input has its `name` and `amount`; its `code` is left empty here.

`tally` lists the inputs on air and up next, also those on overlays and inside other
inputs. An input that is both is only in `program`.

While a transition runs, `transition` is
`{ "kind": "fade", "from": 1, "to": 2, "progress": 0.4 }`. While recording,
`recording` is the file path. `input_recordings` lists the inputs being recorded, each
with `input`, `recording_id` and `path`. `streaming` counts the stream's destinations; their
URLs are never sent to clients because they hold stream keys.

### `event`

Sent to every client whenever the show changes, whoever caused it.

```json
{ "type": "event", "event": "program_changed", "from": 1, "to": 2 }
```

| `event` | Fields |
|---|---|
| `input_added` | `input` |
| `input_retry_requested` | `input` |
| `input_failed` | `input`, `error`; once per outage, however often Mixora retries |
| `input_recovered` | `input`; a failed input delivers again |
| `backup_changed` | `input`, `backup` |
| `backup_took_over` | `input`, `backup`; the input failed on air and its backup is on air instead |
| `ptz_changed` | `input`, `camera` |
| `ptz_requested` | `input`, `command` |
| `ptz_failed` | `input`, `error`; a command did not reach the camera, or the camera refused it |
| `input_removed` | `input` |
| `source_changed` | `input`; it shows something else now |
| `input_renamed` | `input`, `name` |
| `transform_changed` | `input`, `transform` |
| `input_moving` | `input`, `transform`, `duration_ms`; it started to glide there, and `transform_changed` follows on arrival |
| `shots_changed` | `input`, `shots` |
| `effect_changed` | `input`, `name` (null when taken away) |
| `effect_amount_changed` | `input`, `amount` |
| `effect_failed` | `input`, `error`. The input is shown without the effect |
| `layers_changed` | `input`, `layers` |
| `mix_preview_changed`, `mix_program_changed` | `mix`, `from`, `to` |
| `mix_transition_started` | `mix`, `kind`, `from`, `to` |
| `mix_transition_position_changed` | `mix`, `position`, for intermediate manual moves |
| `mix_transition_cancelled`, `mix_transition_completed` | `mix`, `kind` |
| `audio_changed` | `input`, `audio` |
| `bus_changed` | `bus`, `settings` |
| `loudness_reset` | `bus`; its loudness is measured from now |
| `output_bus_changed` | `output`, `bus` |
| `bus_failed` | `bus`, `error`; its sound device does not work. Mixora retries every two seconds |
| `bus_recovered` | `bus`; it plays again, or was turned off |
| `title_changed` | `input`, `title` |
| `graphic_changed` | `input`, `graphic` |
| `graphic_stepped` | `input` |
| `timer_started`, `timer_stopped`, `timer_reset` | `input` |
| `timer_ticked` | `input`, `seconds` now shown |
| `timer_ended` | `input`; a countdown reached zero or a stopwatch its length |
| `minute_started` | `time`, the local time of day such as `"19:30"`; `date`, such as `"2026-12-31"`; `weekday`, such as `"thursday"` |
| `playback_changed` | `input`, `playback` |
| `seeked` | `input`, `position_ms` |
| `playlist_changed` | `input`, `playlist` |
| `playlist_item_changed` | `input`, `item` |
| `playlist_ended` | `input` |
| `page_changed` | `input`, `page`, `pages`; a PDF turned to another page, or was opened and has this many |
| `overlay_changed` | `channel`, `input` (null clears the channel) |
| `overlay_effect_changed` | `channel`, `effect` |
| `overlay_entered`, `overlay_left` | `channel`, `input`; its effect ended. Not sent for instant changes |
| `data_source_saved`, `data_source_removed`, `data_reload_requested` | `name` |
| `data_changed` | `name`, `rows`; what was read is different now |
| `data_row_changed` | `name`, `row` |
| `data_failed` | `name`, `error`; once per outage. The last rows stay |
| `data_recovered` | `name` |
| `transition_buttons_changed` | `buttons` |
| `stinger_changed` | `slot`, `stinger` (null when emptied) |
| `custom_transition_changed` | `slot`, `name` (null when emptied) |
| `custom_transition_failed` | `slot`, `error`. The transition is shown as a fade |
| `scene_saved`, `scene_recalled`, `scene_removed` | `name` |
| `trigger_saved`, `trigger_removed` | `name` |
| `trigger_ran` | `name`, sent before the events of its actions |
| `trigger_cancelled` | `name`, when a waiting trigger is stopped |
| `macro_started`, `macro_stopped` | `name`; `trigger_saved` follows unless nothing was recorded |
| `trigger_skipped` | `name`, when a condition of `only_if` does not hold |
| `script_saved`, `script_removed` | `name` |
| `script_started` | `name`, `run`, the number of this run |
| `script_logged` | `name`, `text` |
| `script_stopped` | `name`, `error` when it failed |
| `guest_waiting_changed` | `input`, `waiting` |
| `guest_message` | `input`, `from` (`producer` or `guest`), `text` |
| `variable_changed` | `name`, `from`, `to`; null when it did not exist or was removed |
| `trigger_failed` | `name`, `error`; its other actions still run |
| `rundown_changed` | `items`, how many there are |
| `rundown_item_started` | `item`, `name` |
| `rundown_ticked` | `item`, `seconds` it has been going |
| `rundown_ended` | |
| `preview_changed` | `from`, `to` |
| `program_changed` | `from`, `to` |
| `transition_started` | `kind`, `from`, `to` |
| destination_changed | destination (zero-based index), status |
| transition_position_changed | position, for intermediate manual moves |
| transition_cancelled | kind, when the T-bar returns to zero without swapping buses |
| `transition_completed` | `kind` |
| `screen_changed` | `screen`, `source`, `display` (null when off) |
| `omt_output_changed` | `feed`, `on`, and `error` when the output failed rather than being turned off |
| `multiview_changed` | `multiview` |
| `tally_changed` | `program`, `preview`: the inputs on air and up next, as in the state's `tally` |
| recording_finalized | result contains recording_id, path and error (null on successful close) |
| `snapshot_requested`, `snapshot_saved` | `path`; saved means the file is complete |
| `snapshot_failed` | `path`, `error` |
| `files_requested` | `folder`, null when only checking |
| `files_searched` | `found`, how many were found again; `missing`, the files that are still not there; `error` or null |
| `files_relinked` | `files`, how many places in the show now use another file |
| `bundle_requested` | `folder` |
| `bundle_saved` | `folder`, `missing`: files that could not be copied |
| `bundle_failed` | `folder`, `error` |
| `title_save_requested` | `input`, `path` |
| `title_saved` | `input`, `path`, `missing`: pictures that could not be included |
| `title_open_requested` | `path` |
| `title_opened` | `input`: the new input, `path` |
| `title_file_failed` | `path`, `error` |
| recording_started | recording_id, `path`, `codec` |
| recording_stopped | recording_id, `error` when the recording failed |
| `input_recording_started` | `input`, `recording_id`, `path`, `codec` |
| `input_recording_stopped` | `input`, `recording_id`, `error` when the recording failed |
| `replay_changed` | `seconds`, zero when off; `error` when the replay failed |
| `instant_replay_started` | `folder`, `cameras` |
| `instant_replay_stopped` | `error` when no camera could be recorded any further |
| `replay_camera_failed` | `camera`, counted from 1, and `error`; the others go on |
| `replay_marked` | `position_ms`, where the next moment begins |
| `replay_event_saved` | `moment`; it is new or was changed |
| `replay_event_moved` | `id`, `place` |
| `replay_event_removed` | `id` |
| `replay_export_started` | `path`, `moments`, `angles` |
| `replay_export_progressed` | `percent` |
| `replay_exported` | `path`; the file is complete |
| `replay_export_stopped` | `path`, `error` when the export failed rather than being stopped |
| `replay_player_changed` | `input`, `player` as in the state |
| `replay_ticked` | `length_ms` recorded so far, `positions` of the replay inputs: `input`, `position_ms`; four times a second |
| `replay_ended` | `input`; it played its last moment to the end |
| `clip_requested` | `path`, `seconds` |
| `clip_saved` | `path`; the file is complete |
| `clip_failed` | `path`, `error` |
| `destinations_set` | `destinations`, a count |
| `streaming_started` | `destinations`, a count |
| `streaming_stopped` | `error` when the stream failed: every destination failed |
| `stream_destination_lost` | `destination`, its index in the list, and `error`; the others stream on |

### `operators`

Who is connected over the WebSocket or TCP. Sent after the first `state`, and whenever
someone comes or goes. `name` is empty for someone who gave none.

```json
{ "type": "operators", "you": { "name": "Ben", "role": "audio" },
  "operators": [{ "name": "Dana", "role": "director" }, { "name": "Ben", "role": "audio" }] }
```

### `result` and `error`

The reply to a request. `id` is copied from the request (`null` if it had none).

```json
{ "type": "result", "id": 7, "events": [{ "event": "input_added", "input": 3 }] }
{ "type": "error", "id": 8, "message": "no input is selected in preview" }
```

A successful action's events are also broadcast as `event` messages, so the
sender sees them twice. Clients that track state should update from `event`
messages only.

## Requests

```json
{ "id": 7, "method": "apply", "action": { "action": "cut" } }
{ "id": 8, "method": "get_state" }
```

`id` is optional and can be any JSON value.

### Actions

| `action` | Fields | Notes |
|---|---|---|
| `add_input` | `name`, `source` | `source` is `{"type":"color","color":[r,g,b,a]}`, `{"type":"test_pattern","pattern":"color_bars"}`, `{"type":"image","path":"..."}`, `{"type":"pdf","path":"...","page":1}` (`page` is optional; Mixora fills in `pages`, their number; also takes `.pptx`, `.ppsx`, `.ppt`, `.pps` and `.odp` files if LibreOffice is installed, or the one at `MIXORA_OFFICE`), `{"type":"video","path":"..."}`, `{"type":"title","title":{"items":[...]}}` (see [titles](#titles)), `{"type":"graphic","graphic":{"page":"..."}}` (see [HTML graphics](#html-graphics)), `{"type":"image_sequence","path":".../frame-0001.png","fps":{"num":30,"den":1}}`, `{"type":"audio","path":"..."}`, `{"type":"browser","url":"..."}`, `{"type":"stream","url":"..."}` (`rtsp://`, `rtmp://`, `srt://`, `omt://HOST (Name)` or `omt://address:port`, or HLS over `http://`, also encrypted), `{"type":"guest","key":"...","waiting":true}` (see [guests](how-to/guests.md); the key is the secret in the link, and nobody hears a guest who is `waiting`, which is `false` unless given), `{"type":"mix","preview":2,"program":1}` (a [switcher of its own](how-to/mixes.md); both are optional), `{"type":"virtual_set","room":"news","desk":true,"color":[r,g,b,a]}` (a [room drawn in 3D](how-to/virtual-sets.md): `news`, `daylight`, `stage` or `empty`; `color` is for the lights and trim), `{"type":"screen","screen":"..."}` (missing or empty `screen` is the system's first), `{"type":"window","app":"...","title":"..."}` (the program and title of an open window; without that title, another window of the program), `{"type":"camera","device":"..."}` or `{"type":"audio_device","device":"...","channels":[3,4]}` (empty or missing `device` picks the system default; `channels` is a left and a right one, or one for mono, counted from 1, and without it the usual ones are heard). An image sequence is named by its first numbered frame; `fps` defaults to 30. Animated GIFs play as `video`. A browser input renders the page at the show resolution with a transparent background, using an installed Chrome, Edge, Chromium or Brave (or the one at `MIXORA_BROWSER`) |
| retry_input | input | Reopen a failed source in place. Failed capture devices retry every five seconds. |
| `set_backup` | `input`, `backup` | When `input` fails on Program or an overlay, `backup` takes its place, or the first of its own backups that works. A paused clip starts. The backup stays on air when the input works again. `null` turns this off |
| `set_ptz` | `input`, `camera` | `camera`: `{"address": "192.168.1.50", "protocol": "visca_ip"}`. Protocols: `visca_ip` (Sony, the default), `visca_udp` and `visca_tcp`. A port may follow the address; otherwise it is 52381, 1259 or 5678. `null` turns this off |
| `ptz` | `input`, `command` | `{"move": {"pan": 0.5, "tilt": 0, "zoom": -1}}` keeps moving at these speeds, from -1 to 1, until `{"move": {}}`. Others: `"home"`, `{"save_preset": 1}`, `{"recall_preset": 1}` and `{"focus": "auto"}`, or `manual`, `near`, `far` and `stop` |
| `remove_input` | `input` | |
| `rename_input` | `input`, `name` | |
| `use_template` | `template` | Fills a show without inputs: `basic`, `interview`, `presentation` or `sports`. Cameras and slides start as titles with their name; give them a source with `set_source` |
| `set_source` | `input`, `source` | Shows something else on this input, also on air, with a `source` as in `add_input`. The name, placement, look, sound settings, layers and overlays stay. The old picture stays until the new one is ready. An input that a stinger uses only takes another clip |
| `set_transform` | `input`, `transform` | Missing transform fields use their defaults. For a virtual set this is the camera in the room, also in shots and moves |
| `move_input` | `input`, `transform`, `duration_ms` | Glides there from where the input is, starting and stopping gently, in up to 60000 ms. `set_transform` ends a move |
| `save_shot` | `input`, `name` | Saves the input's placement, or where it is moving to, in its `shots`. Replaces a shot with that name |
| `recall_shot` | `input`, `name`, `duration_ms` | Glides to a shot. Without `duration_ms` it jumps |
| `remove_shot` | `input`, `name` | |
| `add_shot_input` | `input`, `shot`, `name` | Adds an input called `name` that stays on this shot, with the full detail of the source |
| `set_color` | `input`, `color` | `brightness` -1 to 1; `contrast` and `saturation` 0 to 4; `gamma` 0.1 to 4; `gain` is `[red, green, blue]`, each 0 to 4. Missing fields are neutral |
| `set_key` | `input`, `key` | `{"type":"none"}`, `{"type":"chroma","color":[r,g,b,a],"similarity":0.4,"smoothness":0.1,"spill":0.5}` or `{"type":"luma","low":0.1,"high":1,"smoothness":0.1}`. Amounts are 0 to 1. Luma keeps brightness between `low` and `high` |
| `set_effect` | `input`, `effect` | `effect` is `{"name", "code", "amount"}`, where `code` is a [WGSL function](how-to/colour-and-keying.md#your-own-effects) of up to 64 KB. Null takes the effect away |
| `set_effect_amount` | `input`, `amount` | 0 to 1 |
| `set_layers` | `input`, `layers` | Draws other inputs on top of this one's picture, bottom to top: `[{"input":2,"transform":{"x":0.3,"scale":0.25}}]`. Replaces the whole list; an empty list removes them. As many as the graphics card can draw, inside each other to any depth, but never in a loop. The input then moves, fades and switches as one picture. In a virtual set a layer has a `distance`, up to 100: 1 for people (the default), 2 for the wall, and less than 0.8 for in front of the desk |
| `set_audio` | `input`, `audio` | `gain_db` from -96 (silent) to 12, `muted`, `solo`, `follow_video`, `delay_ms` (0 to 2000), `eq` (`low_db`, `mid_db` and `high_db`, each -15 to 15), `gate_db` (-80 to 0, or `null` for off) and `compressor` (`threshold_db` -60 to 0, `ratio` 1 to 20 and `makeup_db` 0 to 24, or `null` for off). `buses` lists where the input is heard: `master` (the default) and `a` to `g`. `hears` is the bus sent back to a guest, without the guest: `master` unless given. Missing fields use their defaults |
| `set_bus` | `bus`, `settings` | `settings` is `{"gain_db", "muted", "device", "channels", "without"}`. `channels` picks those of the device that play the bus: `[3,4]` for a left and a right one, `[5]` for both sides mixed on one, or `[]` (the default) for the usual ones. `without` is an input number: the bus then carries what the master does except that input, whatever the inputs choose. The master cannot have one. `device` is `"off"`, `"system"` for the computer's default output, `{"named":"..."}`, or `"auto"` (the default): the master plays on the default output and the others are not played. State lists changed buses in `buses`. The headless server mixes the buses but plays none |
| `reset_loudness` | `bus` | Measures the [loudness](#audio-meters) of `master` or `a` to `g` from now on |
| `set_output_bus` | `output`, `bus` | The buses that `recording`, `streaming` or `replay` takes its sound from, such as `["master", "a"]`, from its next start. Each is a track of its own; RTMP carries only the first. State lists them in `output_buses` |
| `set_title` | `input`, `title` | Title inputs only; see [titles](#titles). The old picture stays until the new one is ready |
| `set_graphic` | `input`, `graphic` | Graphic inputs only; see [HTML graphics](#html-graphics). The old page stays until the new one is ready |
| `next_graphic_step` | `input` | Calls the page's `next` function |
| `set_playback` | `input`, `playback` | Video and audio files, image sequences and playlists; `playback` is `{"playing":bool,"looping":bool}` |
| `start_timer`, `stop_timer`, `reset_timer` | `input` | Title inputs only. Starting a timer that has ended starts it over |
| `seek` | `input`, `position_ms` | Video and audio files and playlists; moves within the current file |
| `set_playlist` | `input`, `files`, `shuffle`, `still_ms` | Replaces the files, 1 to 1000. `shuffle` is off and `still_ms`, the time a picture stays, is 5000 unless given. The current file goes on playing if it is still in the list |
| `set_item` | `input`, `item` | Starts a file of a playlist or shows a page of a PDF, counted from 1 |
| `next_item`, `previous_item` | `input` | At either end of a playlist these go around only if it loops. They also turn the pages of a PDF, which never go around |
| `set_overlay` | `channel`, `input` | Program channels, drawn in order above transitions. Pass a null input to clear. A show starts with 8; using a higher one, up to 1000, adds the channels up to it. State has all of them in `overlays`, in channel order |
| `set_overlay_effect` | `channel`, `effect` | How inputs come on and go off, such as `{"enter": "wipe", "enter_ms": 500, "leave": "fade", "leave_ms": 300}`. Zero, the default, is instant; the longest is 60000. State has one for each channel in `overlay_effects` |
| `save_scene` | `name`, optional `keep_overlays` | Saves Preview, Program, overlays and how those inputs look. Overlay channels in `keep_overlays` are left alone on recall, and so are channels added after the scene was saved. An existing scene with the name is replaced |
| `recall_scene` | `name` | Everything changes on one frame. Fails without changing the show if an input is gone |
| `remove_scene` | `name` | |
| `set_trigger` | `trigger` | See [triggers](#triggers). An existing trigger with the name is replaced |
| `run_trigger` | `name` | Starts it by hand, whatever its `when`; its delay still applies |
| `set_script` | `script` | `{"name", "language", "code"}`; `language` is `lua`, `javascript` or `typescript`. See [Write a script](how-to/scripts.md). Replaces the script with that name; a run that is going on is not changed |
| `run_script` | `name` | Refused while it is running |
| `stop_script` | `name` | From then on it can do nothing more |
| `remove_script` | `name` | Stops it too |
| `set_guest_waiting` | `input`, `waiting` | `false` lets a guest in from the waiting room; refused as `true` while they are on air |
| `send_guest_message` | `input`, `text`, `from` | 1 to 500 characters. `from` is `producer` unless given |
| `set_variable` | `name`, `value` | A number, `true`, `false` or a text, see [variables](#conditions-and-variables) |
| `add_to_variable` | `name`, `amount` | Only for a number; a negative amount counts down |
| `remove_variable` | `name` | |
| `cancel_triggers` | | Stops every trigger that is waiting |
| `find_files` | `folder`, optional | Lists media files that are not there in `files_searched`. With a folder, first looks in it and the folders inside for files with the same names, and uses those |
| `relink_files` | `files`, a map from old to new paths | Uses other files everywhere in the show: inputs, playlists, titles, data, triggers and the rundown |
| `save_bundle` | `folder`, new or empty | Saves the show with a copy of its media. `bundle_saved` or `bundle_failed` follows |
| `save_title` | `input`, `path`, which ends in `.mixora-title` | Saves a title with its pictures as [one file to share](how-to/titles.md#share-a-design). `title_saved` or `title_file_failed` follows |
| `open_title` | `path` | Adds the title in the file as an input. `title_opened` or `title_file_failed` follows |
| `set_rundown` | `items` | See [rundown](#rundown). The running item goes on if an item with its name is still there |
| `start_rundown_item` | `item` | Counted from 1. Runs its actions, also when it is already running |
| `next_rundown_item` | | Starts the first item, or the one after the running one. Ends the rundown after the last |
| `stop_rundown` | | Program stays as it is |
| `start_macro` | `name` | Records every action clients and the desktop app take, with its timing |
| `stop_macro` | | Saves the recording as a trigger that runs by hand |
| `remove_trigger` | `name` | |
| `set_preview` | `input` | |
| `set_program` | `input` | |
| `cut` | | Swaps preview and program |
| `transition` | `kind`, `duration_ms` | `kind`: `fade`, `alpha_fade`, `wipe`, `slide`, `zoom`, `fly`, `merge`, `{"stinger": 1}` for the clip in slot 1, or `{"custom": 1}` for the custom transition in slot 1. A stinger uses its own length, not `duration_ms` |
| `set_transition_buttons` | `buttons` | Replaces the saved buttons: up to 32 of `{"kind", "duration_ms"}`, each up to 60,000 ms. State lists them in `transition_buttons`. To press one, send `transition` with its values |
| `quick_play` | `input`, `kind`, `duration_ms` | Restarts and plays the input while taking it to program |
| `set_stinger` | `slot`, `stinger` | Slots 1–8. `stinger` is `{"input", "cut_ms", "duration_ms"}`: a video or image sequence input that plays in front, when the shot behind it changes, and how long it lasts (up to 60,000 ms). Null empties the slot. The input stops, no longer loops and waits at its start. State lists the slots in `stingers` |
| `set_custom_transition` | `slot`, `transition` | Slots 1–8. `transition` is `{"name", "code"}`, where `code` is a [WGSL function](how-to/switching.md#your-own-transitions) of up to 64 KB. Null empties the slot. State lists the names in `custom_transitions` |
| `set_mix_preview`, `set_mix_program` | `mix`, `input` | `mix` is the number of a mix input. Refused while the mix is changing, and for an input that holds the mix |
| `cut_mix` | `mix` | Swaps the mix's Preview and Program |
| `mix_transition` | `mix`, `kind`, `duration_ms` | Any effect but a stinger or custom transition. State shows it in the mix's `transition` |
| `set_mix_position` | `mix`, `kind`, `position` | The mix's T-bar, 0.0 to 1.0; 1.0 completes and 0.0 cancels |
| `set_transition_position` | `kind`, `position` | T-bar, 0.0 to 1.0; 1.0 completes. Not for stingers |
| `set_screen` | `screen`, `source`, optional `display` | Fills one of this computer's displays, counted from 1, with a picture. Without `display` the screen is off. There are 4 screens; state lists them in `screens`. `source` is `{"show":"program"}`, `preview`, `multiview`, `black`, or `{"show":"input","input":3}`. Needs the desktop app: the headless server has no windows |
| `set_omt_output` | `feed`, `on` | Offers a picture to [OMT programs on the network](how-to/screens.md#send-a-picture-to-another-program), or stops. `feed` is `{"show":"program"}`, `preview`, `multiview`, or `{"show":"input","input":3}`. State lists the ones that are on in `omt_outputs`; show files do not keep them |
| `set_multiview` | `multiview` | See [Multiview](#multiview) |
| `start_recording` | `path`, optional `codec` | Records program with its audio; the extension picks the container: `.mp4`, `.mov` or `.mkv`. `codec` is `h264` (default, with AAC) or `prores` (with PCM, `.mov` only) |
| `stop_recording` | | |
| `start_input_recording` | `input`, `path`, optional `codec` | Records one input to a file of its own, on air or not, with its sound before its effects and fader. Files and codecs as for `start_recording` |
| `stop_input_recording` | `input` | Removing an input stops it too |
| `snapshot` | `path` | Saves the next program frame as `.png` or `.jpg`, replacing a file with that name. `snapshot_saved` or `snapshot_failed` follows |
| `set_replay` | `seconds` | Keeps the last seconds of program in memory for clips: up to 300, or 0 for off. Not saved in the show file |
| `save_clip` | `path`, `seconds` | Saves the end of the replay as `.mp4`, `.mov` or `.mkv`. `clip_saved` or `clip_failed` follows |
| `start_instant_replay` | `folder`, `cameras` | See [Instant replay](#instant-replay) |
| `stop_instant_replay` | | What was recorded can still be played |
| `mark_replay_in` | optional `input` | A moment begins here: at the picture of this replay input, or now |
| `mark_replay_out` | optional `input` | Keeps the moment since `mark_replay_in` |
| `add_replay_event` | `seconds`, optional `input` | Keeps the last seconds as a moment |
| `set_replay_event` | `event` | Changes the moment with its `id` |
| `move_replay_event` | `id`, `place` | Moves it in the list, counted from 1 |
| `remove_replay_event` | `id` | Its pictures stay |
| `play_replay_events` | `input`, `events` | Plays the moments with these ids one after another |
| `export_replay_events` | `path`, `events`, optional `input` | Writes the moments with these ids one after another to an `.mp4`, `.mov` or `.mkv` file without sound. Moments without an `angle` show the angles of the replay input, or camera 1. One export at a time |
| `stop_replay_export` | | No file is left |
| `set_replay_angles` | `input`, `angles` | Up to four cameras, counted from 1 |
| `set_replay_speed` | `input`, `speed` | 0.5 is half as fast, -1 is backwards; up to 8 either way |
| `set_replay_playing` | `input`, `playing` | |
| `step_replay` | `input`, `frames` | Moves that many frames, or back when negative, and holds. `seek` works too |
| `follow_replay` | `input` | Shows what is being recorded |
| `start_streaming` | `destinations` | Every destination is an `rtmp://`, `rtmps://` or `srt://` URL with the stream key, or the `https://` address of a WHIP server and, after a space, its token, or the path of an `.m3u8` file to write HLS |
| `set_destinations` | `destinations` | Remembers where the next stream goes, for a `start_streaming` with an empty list. Forgotten when Mixora closes |
| `stop_streaming` | | |

### Instant replay

```json
{ "action": "start_instant_replay", "folder": "/replays/match-1", "cameras": [
  { "input": 1 },
  { "input": 2, "folder": "/disk2/match-1" }
] }
```

Records 1 to 8 inputs without sound. Each writes `camera-N.mjpeg` and `camera-N.index` in the
common folder or its own. A camera fails if its files are already there. Starting again
clears the moments.

An input with the source `{ "type": "replay", "angles": [1] }` plays them. One angle fills the
picture, two are side by side and up to four make a quad.

```json
{ "id": 1, "start_ms": 61500, "end_ms": 66500, "angle": 2, "speed": 0.5,
  "folder": "Goals", "tags": ["home"], "note": "Header" }
```

A moment with an `angle` switches the input to that camera; without one the angles stay.

`instant_replay` in the state has `recording`, `folder`, `cameras`, the `failed` ones,
`length_ms`, `marked_ms`, `moments`, `export` with its `path` and `percent`, and `players`: for each replay input its `angles`,
`position_ms`, `speed`, `playing`, `live` and the `event` it plays.

### Multiview

```json
{ "action": "set_multiview", "multiview": {
  "layout": "two_and_eight",
  "views": [{ "show": "preview" }, { "show": "program" }, { "show": "input", "input": 3 }, { "show": "clock" }]
} }
```

`layout` is `two_and_eight` (the default), `one_and_five`, `four`, `nine` or `sixteen`.
`views` fills its places from the top left; the large ones come first. A view shows
`preview`, `program`, an `input`, the `clock` or nothing (`empty`). Without `views`, the
multiview shows preview, program and then the inputs in order. `hide_labels` and
`hide_meters` turn off the names and the audio meters. Send it to a display with
`set_screen`.

### Titles

A title is a list of `items`, drawn in order, over a transparent background. Positions
and sizes are fractions of the output, so 0.5 is halfway across or down.

```json
{ "action": "set_title", "input": 4, "title": { "items": [
  { "type": "box", "x": 0.06, "y": 0.76, "width": 0.45, "height": 0.15, "color": [16, 20, 28, 225] },
  { "type": "text", "text": "Ada Lovelace", "x": 0.08, "y": 0.78, "size": 0.06, "bold": true }
] } }
```

Text also takes `color` (white if missing), `align` (`left`, `center` or `right`: which part
of the line sits at `x`) and `font` (an installed font's name). An `image` item takes
`path`, `x`, `y`, `width` and `height`, and is drawn as large as fits in that area, in its
middle. If the file cannot be read, the input reports the error and its old picture stays;
use `retry_input` once the file is there. A title holds up to 64 items,
and each text up to 2000 characters. Start a new line with `\n`.

A `ticker` item is one line that keeps running right to left while the title is on air, and
stands still in Preview. Each line of its `text` is one message:

```json
{ "type": "ticker", "text": "First message\nSecond message", "x": 0, "y": 0.91, "size": 0.04 }
```

`x` and `width` (1 if missing) set the area it runs through, and `speed` (0.08 if missing) how
many output widths it moves a second, up to 1. `size` is at most 0.1. It also takes `color`,
`bold` and `font`.

Any item can take a `motion`, played when the title goes on air:

```json
{ "type": "box", "x": 0.06, "y": 0.76, "width": 0.45, "height": 0.15, "color": [16, 20, 28, 225],
  "motion": { "effect": "wipe", "delay_ms": 120, "duration_ms": 500 } }
```

`effect` is `cut` (the default), `fade`, `rise`, `wipe`, `from_left` or `from_right`. Both times
are at most 60000. Taking the title off its overlay channel plays everything backwards, in
place of the channel's effect. `overlay_entered` and `overlay_left` say when it is done.

`{timer}`, `{time}`, `{time:seconds}` and `{time:12}` in a text are replaced by the title's
timer or the time of day. The optional `timer` sets how it counts:

```json
{ "timer": { "count": "down", "length_ms": 300000 }, "items": [] }
```

`count` is `up` (the default) or `down`. A stopwatch stops at `length_ms`, or never if it
is 0. The longest is 24 hours. `timers` in the state lists each title that shows a timer:
`{ "input": 3, "running": true, "seconds": 297 }`. Timers follow the show's frames, and
how far one has got is not saved with the show.

Image paths are read by the server, relative to its working directory. In a show file
they are relative to the folder of that file.

### Data sources

A data source is a table read from a file or web address again and again. It has a current row:

```json
{ "action": "set_data_source", "source": {
  "name": "Scores", "from": "https://example.com/scores.json", "kind": "auto", "part": "league.teams",
  "header": true, "check_seconds": 5, "auto_next_ms": 0, "looping": false } }
```

Only `name` and `from` are required; the other values above are the defaults, except `part`,
which is empty. `kind` is `auto`, `csv`, `excel`, `json`, `xml` (also RSS and Atom), `text` or `chat`.
`part` is the sheet of a spreadsheet, or the path to the rows in JSON or XML. `check_seconds: 0`
reads once. With `auto_next_ms` the next row comes by itself. A source with the same name is
replaced. Files are read by the server, up to 16 MB, 10,000 rows and 200 columns.

`set_data_row` (`name`, `row` from 1), `next_data_row`, `previous_data_row`, `reload_data` and
`remove_data_source` (`name`) do the rest.

A live chat is a source too, known by its address: `twitch.tv/name`, a YouTube live link (with an
API key in `part`), or `ircs://[user:password@]server[:port]/channel`. Its columns are `Name`,
`Text` and `Id`, with the newest comment last and at most 1,000 of them. Row 1 is always empty, so
`set_data_row` with row 1 shows none. The current row follows its comment without a
`data_row_changed`; a deleted comment keeps its row and `Id` but is empty. `check_seconds` is not
used.

In a title's text, a ticker or an image path, `{Scores.Team}` is the cell of the current row,
`{Scores.Team:3}` of row 3, and `{Scores.Team:all}` is every row on its own line.

`data` in the state lists each source with its current row, but not its address, which could
hold a password:

```json
{ "name": "Scores", "columns": ["Team", "Points"], "rows": 14, "row": 2, "values": ["Lions", "3"], "error": null }
```

If a source cannot be read, its last rows stay and `error` says why.

### HTML graphics

```json
{ "action": "set_graphic", "input": 5, "graphic": {
  "page": "https://example.com/name.html", "data": { "name": "Ada", "role": "Engineer" }, "leave_ms": 500 } }
```

`page` is a web address or the path of an HTML file. The page's `update` function gets `data`
as JSON text, `play` runs when the graphic reaches Program and `stop` when it is taken off.
With `leave_ms`, at most 60000, the page stays on its overlay channel that long after `stop`,
in place of the channel's effect; then `overlay_left` follows. Send the whole graphic each
time: with the same `page`, only `update` is called. A new page replaces the old one once it
has loaded. If it fails or takes over 30 seconds, `input_failed` follows and the old page
stays; use `retry_input` to try again. See [how to make a template](how-to/graphics.md#make-a-template).

### Triggers

A trigger runs actions when an event happens. This one shows input 2 on overlay
1, two seconds after input 1 goes on air, unless input 1 has left by then:

```json
{ "method": "apply", "action": { "action": "set_trigger", "trigger": {
  "name": "Host title",
  "when": { "event": "program_changed", "to": 1 },
  "cancel_when": { "event": "program_changed", "from": 1 },
  "delay_ms": 2000,
  "actions": [{ "action": "set_overlay", "channel": 1, "input": 2 }]
} } }
```

- `when` lists fields the event must have, from the event table above. Leave it
  out for a macro that only runs with `run_trigger`.
- `cancel_when` works the same way and stops the trigger while it waits.
- `only_if` lists conditions that must all hold when the wait is over, see
  [conditions](#conditions-and-variables). Otherwise `trigger_skipped` is sent and nothing runs.
- If the event happens again while the trigger waits, the wait starts over.
- `actions` can be any actions. Add `after_ms` to an action to run it that long
  after the first ones. `start_streaming` must have an empty
  `destinations` list, which reuses the last ones or those of `set_destinations`:
  stream keys are never saved.
- `{date}` and `{time}` in the file name of `start_recording`,
  `start_input_recording`, `snapshot` and `save_clip` become the date and time the trigger runs, such as `2026-12-31` and
  `19-30-05`. Without them a daily recording replaces the one of the day before.

The state lists the names in `scenes` and `triggers`. `recording_macro` is the
name of the macro being recorded, or null.

### Conditions and variables

A variable is a number, `true`, `false` or a text that is kept under a name and
saved with the show. This trigger shows input 2 whenever the third goal, or a
later one, is counted while input 1 is on air:

```json
{ "method": "apply", "action": { "action": "set_variable", "name": "Goals", "value": 0 } }
{ "method": "apply", "action": { "action": "set_trigger", "trigger": {
  "name": "Celebrate",
  "when": { "event": "variable_changed", "name": "Goals" },
  "only_if": [
    { "if": { "variable": "Goals" }, "is": "at_least", "value": 3 },
    { "if": "program", "value": 1 }
  ],
  "actions": [{ "action": "set_overlay", "channel": 1, "input": 2 }]
} } }
{ "method": "apply", "action": { "action": "add_to_variable", "name": "Goals", "amount": 1 } }
```

- `if` is `{"variable": name}`, `program`, `preview`, `{"overlay": channel}`,
  `recording` or `streaming`. The inputs are compared by number; `recording` and
  `streaming` are `true` or `false`.
- `is` is `equal` (the default), `not_equal`, `above`, `at_least`, `below` or
  `at_most`. The last four need a number and never hold for anything else.
- `value` is `true` if left out. `null` means nothing, such as an empty overlay
  channel or a variable that does not exist.
- Triggers that are due on the same frame are all checked before any of them runs. So two
  triggers with opposite conditions are an "if … else …".
- A trigger can also wait for `{"event": "trigger_skipped", "name": …}`.

The state has the values in `variables`.

### Rundown

The parts of a show, in order. This one starts with ten seconds of input 1 and then
goes to a talk by itself:

```json
{ "method": "apply", "action": { "action": "set_rundown", "items": [
  { "name": "Opening", "duration_ms": 10000, "auto_next": true,
    "actions": [{ "action": "set_program", "input": 1 }] },
  { "name": "Talk", "duration_ms": 600000,
    "actions": [{ "action": "recall_scene", "name": "Talk" }] }
] } }
```

- Only `name` is required. A `duration_ms` of 0 means the length is not known.
- `auto_next` starts the next item when the time is over, so it needs a `duration_ms`.
- `actions` can be any actions, with the same rule for `start_streaming` as in
  [triggers](#triggers). If one fails, `trigger_failed` gives its name as
  `Rundown: Talk` and the others still run.
- A rundown has at most 500 items. An empty list removes it.

The state has `rundown` with `items`, the running `item` and its `seconds`. The last two are
null when it is not running.

## Example

With Python and the `websockets` package:

```python
import asyncio, json, websockets

async def main():
    async with websockets.connect("ws://127.0.0.1:8088/api/v1/ws") as ws:
        print(json.loads(await ws.recv()))  # state
        await ws.send(json.dumps({"id": 1, "method": "apply",
            "action": {"action": "transition", "kind": "fade", "duration_ms": 1000}}))
        async for message in ws:
            print(json.loads(message))

asyncio.run(main())
```
