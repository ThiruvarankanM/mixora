# Switch between shots

**Preview** (green) is the next shot. **Program** (red) is what the audience sees.

1. Click an input to put it in Preview.
2. Check it, then click **Cut** (Space) to swap instantly, or **Auto** (Enter)
   to use the selected effect.

The old shot moves to Preview, so the same key takes you back.
Double-click an input to send it straight to Program.

**GO** on a tile does it all in one click: it restarts the clip, plays it and
takes it to Program with the effect chosen beside **Auto**.

## Effects

Choose Fade, Alpha fade, Wipe, Slide, Zoom, Fly or Merge beside **Auto**, and set the
duration in milliseconds (up to 10,000).

Use **Alpha fade** when the next input is partly see-through, such as a title or a logo.
The old picture then fades out behind it. With **Fade** it stays visible through the gaps
until the end, then disappears at once.

Click **+** to keep that effect and duration as its own button, such as
**Wipe 0.3 s**. One click then runs it. Right-click a button to remove it. The
buttons are saved in the show file and also appear on the web remote.

To control the effect by hand, drag the **T-bar**. Reaching the right end
completes the swap. Dragging back to the left end cancels it.

## Stingers

A stinger is a short clip, such as a flying logo, that covers the screen for a
moment. The shot changes behind it, so nobody sees the cut.

1. Add the clip with **Video** or **Image sequence**. It needs a see-through
   background: ProRes 4444, WebM with transparency, or PNG pictures. A clip with
   a green background works too if you [key it](colour-and-keying.md).
2. Open **Stingers**, pick one of the eight slots and choose the clip.
3. Set how long the clip **lasts** and when it **changes the shot**. Choose the
   moment when the clip covers the whole screen.
4. Choose **Stinger 1** beside **Auto**, or click **+** to give it a button.

The clip then waits at its start, ready to play. Its sound is heard as usual, and
overlays stay in front of it. The T-bar does not work with stingers.

## Your own transitions

A custom transition is a small text file that says how one shot becomes the
other. It is written in WGSL, the language graphics cards are programmed in with
[WebGPU](https://www.w3.org/TR/WGSL/). This one opens a circle:

```wgsl
fn transition(uv: vec2f, progress: f32) -> vec4f {
    let size = output_size();
    let distance = length((uv - 0.5) * size) / length(size * 0.5);
    if distance < progress {
        return to_color(uv);
    }
    return from_color(uv);
}
```

The function runs for every pixel. `uv` is its place, from 0, 0 at the top left to
1, 1 at the bottom right. `progress` goes from 0 to 1. The answer is the pixel's
colour. You can use:

| Function | Gives |
|---|---|
| `from_color(uv)` | The colour of the old shot at that place |
| `to_color(uv)` | The colour of the new shot at that place |
| `output_size()` | Width and height of Program in pixels |

1. Save the text as a file that ends in `.wgsl`.
2. Open **Custom transitions**, pick one of the eight slots and choose the file.
3. Choose **Custom 1** beside **Auto** and set its duration, or click **+** to give
   it a button. The T-bar works too.

The show keeps its own copy, so choose the file again after a change. If the text
has a mistake, a message names the line and the transition is a fade instead.
Custom transitions do not work in [mixes](mixes.md) or for overlays.

Try a new transition before the show. One that calculates too much makes Program
stutter, and an endless loop can stop the graphics card.

## Overlays

Use **Overlays** to put an input on top of Program, such as a logo or a name
title. There are eight channels, and channel 8 is in front. Overlays stay on
through cuts and transitions. Choose **Off** to remove one.

## Send Program to a second screen

Click **Screens** in the top bar and pick a display beside **Screen 1**. Press Escape
on that display to close it. See [Fill other screens](screens.md) for more.
