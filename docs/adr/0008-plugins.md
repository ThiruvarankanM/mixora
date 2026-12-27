# ADR 0008: Plugins are folders of data, not programs

- Status: accepted
- Date: 2026-12-27

## Context

People want to add inputs, outputs, effects, transitions and panels, and to share them.
A plugin comes from someone else, so it must not be able to crash the show, slow a frame
down or read the computer's files. It should also work on all three systems without being
built for each.

Options considered:

- Native libraries: fast and able to do anything, including crash Mixora or steal files.
  Each needs a build per system, and every Mixora release could break them.
- WebAssembly: safe and portable, but a large runtime, and frames would have to be copied
  between the GPU and the plugin.
- A folder with a description and files of kinds that Mixora already runs safely.

## Decision

A plugin is a folder with a `plugin.json`. It can offer:

| Part | What it is |
|---|---|
| Inputs | Any input source, such as a web page or graphic in the folder |
| Transitions and effects | WGSL functions, checked before they reach the GPU |
| Scripts | Lua, JavaScript or TypeScript in the script sandbox |
| Panels | Buttons, switches and sliders that send actions |
| Outputs | Streaming services: an address in which only the key is missing |

Using a part becomes ordinary actions. Shaders and scripts are copied into the show, so it
still opens on a computer without the plugin. `mixora-plugin` reads and checks the folders;
the engine does not know about plugins.

A plugin may only name files inside its own folder. Its panels may not name files at all, nor
hold actions that a script may not do either.

Plugins are shared as zip files. There is no shop: a plugin comes from a file or an `https://`
address, and may name the address of its newest version. A package is unpacked into a hidden folder
and checked there before it takes the place of the old one, so a bad download changes nothing.
Mixora only looks for updates when asked.

## Consequences

- One plugin works on every system, and a broken one is an error message.
- Plugins cannot add codecs, drivers or devices. Those belong in Mixora itself.
- Web pages in a plugin run in the browser of the [browser input](0006-browser-input.md)
  and can reach the network.
- Shaders and scripts in a plugin can do what they can do in a show: a shader with an endless
  loop can stop the graphics card, and a script can use every action.
