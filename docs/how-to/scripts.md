# Write a script

A script is a small program that is saved with the show. It can do what buttons and
[triggers](scenes.md) cannot: count, choose, repeat and wait. Write it in Lua, JavaScript
or TypeScript.

1. Open **Scenes → Scripts…**.
2. Type a name, choose the language and write the script.
3. Click **Run script**. This also saves it in the show. What it writes, and the line of a
   mistake, appears below.
4. **Stop script** ends it at any moment.

Later, run it with **Scenes → Run script**, from the [browser remote](remote.md), or with a
trigger, a [rundown](rundown.md) item, a [MIDI](midi.md) or [OSC](osc.md) controller, using
the action `run_script`.

## Examples

Show each input for five seconds, in Lua:

```lua
while true do
  for _, input in ipairs(mixora.state().inputs) do
    mixora.set_preview({ input = input.id })
    mixora.transition({ kind = "fade", duration_ms = 500 })
    mixora.sleep(5000)
  end
end
```

Count how often input 2 goes on air, in JavaScript:

```javascript
let times = 0;
while (true) {
  const event = mixora.next_event();
  if (event.event === "program_changed" && event.to === 2) {
    times += 1;
    console.log(`Input 2 was on air ${times} times`);
  }
}
```

Mute every input except the first, in TypeScript:

```typescript
type Input = { id: number; audio: object };
const inputs: Input[] = mixora.state().inputs;
for (const input of inputs.slice(1)) {
  mixora.set_audio({ input: input.id, audio: { ...input.audio, muted: true } });
}
```

## What a script can use

| | |
|---|---|
| `mixora.cut()`, `mixora.set_preview({ input: 2 })` | Any [action](../api.md#actions) by its name. Gives back its events; stops the script if it is refused, unless you catch the error |
| `mixora.apply({ action: "cut" })` | The same, written as in the API |
| `mixora.state()` | The show as it is now, see [`state`](../api.md#state) |
| `mixora.next_event(1000)` | Waits for the next [event](../api.md#event), here for a second at most. Then it is `null`, or `nil` in Lua. Without a number it waits for ever |
| `mixora.sleep(500)` | Waits, in milliseconds |
| `mixora.log("Hello")` | Writes a line. So do `print` in Lua and `console.log` |
| `mixora.list({})` | Lua only: an empty list, where `{}` would mean an object without fields |

## Good to know

- A script reaches nothing outside Mixora by itself: no files, no network, no other
  programs. But it can do every action, and some of those save files or start a stream. Look
  at the scripts and triggers of a show from someone else before you use it.
- Like a trigger, a script cannot contain stream keys.
- Several scripts can run at once, each once at a time. A script never holds up the picture.
- A script can use 64 MB of memory and be 64 KB long. The last 100 lines it wrote are kept.
- A script that is busy keeps its last 1000 events; older ones are lost.
- Lua is version 5.3. The types in TypeScript are removed, not checked. `setTimeout` and
  `import` are not there; use `mixora.sleep`.
- Scripts do not start again by themselves when you open the show.
