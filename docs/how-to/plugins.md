# Add and make plugins

A plugin is a folder that adds inputs, transitions, effects, scripts, streaming services or
control panels to Mixora. It works the same on Windows, macOS and Linux.

## Use a plugin

1. Click **Plugins**.
2. Click **Install from file…** and pick the plugin's zip file, or type its `https://` address
   and click **Install**. To try it out, zip [the example](../../examples/plugins/starter).
3. Use its parts:

| Beside | A click |
|---|---|
| **Add input** | Adds the input to the show |
| **Add transition** | Puts it in the first empty slot of **Custom transitions** |
| **Add script** | Puts it under **Scenes → Scripts…** |
| **Put on** | Gives the effect to the input you picked |
| **Stream to** | Adds the service, with the key you typed, to the list under **Stream** |
| **Open panel** | Opens a window with the plugin's own buttons, switches and sliders |

- **Update** gets the newest version, if the plugin says where that is. Installing a zip file with
  the same plugin replaces it too. The show keeps running.
- **Remove**, clicked twice, deletes the plugin from this computer.
- You can also copy a plugin's folder into the folder shown in the window, and click
  **Read again**.

A plugin that is not right is listed with the reason, and the others still work.

Transitions, effects and scripts are copied into the show, so the show keeps them without the
plugin. Pictures, clips and pages stay in the plugin's folder;
[**Bundle…**](shows.md#take-a-show-to-another-computer) takes them along. After a plugin is
removed, inputs that use its files miss them the next time the show opens. Stream keys are never
saved.

Only use plugins from people you trust. A plugin cannot run programs or read your files, but its
scripts can do everything in your show, its web pages can reach the Internet, and a bad effect
can stop the graphics card.

To keep plugins somewhere else, start Mixora with `--plugins <folder>`.

## Make a plugin

Make a folder with a `plugin.json`. Only the first four fields are required:

```json
{
  "mixora_plugin": 1,
  "id": "church-pack",
  "name": "Church pack",
  "version": "1.0",
  "author": "Ada",
  "description": "Logo, look and stream of our church.",
  "update": "https://example.org/church-pack.zip",
  "inputs": [{ "name": "Logo", "source": { "type": "image", "path": "logo.png" } }],
  "transitions": [{ "name": "Circle", "file": "circle.wgsl" }],
  "effects": [{ "name": "Negative", "file": "negative.wgsl" }],
  "scripts": [{ "name": "Show every input", "file": "every-input.lua" }],
  "outputs": [{ "name": "Our server", "address": "rtmps://live.example.org/app/{key}" }]
}
```

- `id` has small letters, digits and hyphens. No two plugins may share one.
- `update` is the address of the zip file with the newest version. When its `version` is another
  one, **Update** installs it. Leave the field out if there is no such place.
- `source` is the same as in the [API](../api.md)'s `add_input`.
- Files are named from the plugin's folder and must be in it. Each text file can have 1 MB.
- [Transitions](switching.md#your-own-transitions) and
  [effects](colour-and-keying.md#your-own-effects) are WGSL files. [Scripts](scripts.md) end in
  `.lua`, `.js` or `.ts`.
- An output's address has `{key}` once, where the person's stream key goes.

To share it, zip its folder: at most 100 MB, 2,000 files and 500 MB unpacked.

### Panels

A panel is a list of controls that send [actions](../api.md):

```json
"panels": [{
  "name": "Looks",
  "controls": [
    { "type": "button", "label": "Cut", "actions": [{ "action": "cut" }] },
    { "type": "switch", "label": "Overlay 1",
      "on": [{ "action": "set_overlay", "channel": 1, "input": "{input}" }],
      "off": [{ "action": "set_overlay", "channel": 1, "input": null }] },
    { "type": "slider", "label": "Effect amount", "min": 0, "max": 1,
      "actions": [{ "action": "set_effect_amount", "input": "{input}", "amount": "{value}" }] }
  ]
}]
```

- `"{input}"` stands for the input that the operator picks at the top of the panel.
- `"{value}"` stands for the slider's number. Add `"whole": true` for whole numbers only.
- Actions in a panel cannot name files or stream destinations.
- A panel does not follow the show: a switch or slider shows what was last done in the panel.

Other programs can list and install plugins too: see the [API](../api.md#plugins).
