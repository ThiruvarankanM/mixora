# Use a MIDI controller

Pads, knobs and faders can switch shots, move the T-bar and mix the sound.

## Find out what your controller sends

1. Make a file `midi.json` that holds just `[]`.
2. Start Mixora with `mixora --midi midi.json`.
3. Point at **MIDI** at the top of the window. It lists the connected controllers.
4. Press a pad or move a fader. Its number appears there, such as
   *note 36 on channel 10*.

You can plug the controller in at any time.

## Say what each one does

List them in `midi.json`, then start Mixora again:

```json
[
  {"note": 36, "action": {"action": "set_program", "input": 1}},
  {"note": 37, "action": {"action": "set_preview", "input": 2}},
  {"control": 1, "fader": {"t_bar": "fade"}},
  {"control": 7, "fader": {"input": 1}},
  {"channel": 9, "pitch_bend": true, "fader": {"bus": "master"}}
]
```

Each entry has one of `note`, `control` or `pitch_bend`, and one of these:

- `action`: any [API action](../api.md#actions), done once for each press.
- `fader`: `{"t_bar": "wipe"}` for a transition by hand, `{"input": 3}` for the
  level of an input, or `{"bus": "a"}` for the level of a bus. The top is 0 dB.

The T-bar works in both directions, like the one on a hardware switcher.

Three more settings are optional:

- `channel`, from 1 to 16. Without it, every channel counts.
- `device`, part of the controller's name, if you use more than one.
- `light`, from 0 to 127: how a lit pad looks. On many controllers this picks the
  colour.

## Lights

A pad lights up while its input is on Program, in Preview or on its overlay channel.
Pads that start a recording or a stream are lit while it runs.

## Without a window

`mixora-server --midi midi.json` works the same way.

If a controller is missing on Windows, close other programs that use it.
