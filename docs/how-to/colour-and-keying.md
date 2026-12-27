# Match colours and remove a green screen

Click **Edit** on an input's tile, change the values and click **Apply**. The
input looks the same everywhere it is used: Preview, Program and overlays.

## Colour

| Control | Neutral | Use it to |
|---|---|---|
| Brightness | 0 | Lighten or darken everything |
| Contrast | 1 | Spread or flatten light and dark |
| Saturation | 1 | Strengthen colours; 0 is black and white |
| Gamma | 1 | Lift the midtones without washing out black |
| Red, Green, Blue | 1 | Match one camera's white to another's |

**Reset colour** puts everything back.

## Remove a green screen

1. Under **Key**, choose **Colour** and click the swatch to pick the screen's colour.
2. Raise **Range** until the screen is gone, but stop before the person fades.
3. Raise **Softness** for smoother hair and edges.
4. Raise **Spill removal** if skin or clothes look green.

Then put the input on an overlay channel, with the background on Program.

## Remove black or white

Choose **Brightness**. Pixels darker than **Darkest kept** or brighter than
**Brightest kept** become transparent. Use it for logos on a black background.

Images, videos and web pages that already have transparency need no key.

## Your own effects

An effect is a small text file that changes every pixel of an input. It is written in
WGSL, like [your own transitions](switching.md#your-own-transitions). This one turns the
picture into its negative:

```wgsl
fn effect(uv: vec2f, amount: f32) -> vec4f {
    let color = input_color(uv);
    let negative = 1.0 - color.rgb;
    return vec4f(mix(color.rgb, negative, amount), color.a);
}
```

`uv` is the pixel's place, from 0, 0 at the top left to 1, 1 at the bottom right.
`amount` is the **Effect amount** slider, from 0 to 1. The answer is the pixel's colour;
its last number is how solid it is. You can use:

| Function | Gives |
|---|---|
| `input_color(uv)` | The colour of the input at that place |
| `output_size()` | Width and height of Program in pixels |
| `seconds()` | A clock for effects that move. It starts again every hour |

1. Save the text as a file that ends in `.wgsl`.
2. Click **Edit** on the input's tile and choose the file beside **Effect**.
3. Set **Effect amount** and click **Apply**.

The effect comes last: after the colour, the key and the layers of the input. Buttons,
triggers and scripts can change the amount with
[`set_effect_amount`](../api.md#actions). The show keeps its own copy of the file, so
choose it again after a change. If the text has a mistake, a message names the line and
the input is shown without the effect.

Try a new effect before the show. One that calculates too much makes Program stutter, and
an endless loop can stop the graphics card.
