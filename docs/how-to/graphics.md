# Use HTML graphics

An HTML graphic is a web page that Mixora fills in and tells when to come on and go off.
Templates made for CasparCG work if they take their data as JSON. It needs Chrome, Edge,
Chromium or Brave.

For text you can design in Mixora itself, use a [title](titles.md).

## Put one on air

1. Click **+ Add input → HTML graphic…** and choose the page, such as
   [name.html](../../examples/graphics/name.html). For a page on a server, choose
   **HTML graphic from the web**.
2. Click **Edit** on its tile. Under **Fields**, add each field the page knows and fill it
   in. The example has `name` and `role`.
3. If the page moves when it goes off, set how long that takes, 500 ms for the example.
4. Click **Apply** and choose the graphic on a channel under **Overlays**.

It comes on when it reaches Program. Choose **Off** and it goes off by itself, in place of
the channel's effect. **Next** on its tile moves a graphic with several steps on.
Many graphics show nothing on Preview, because they have not come on yet.

## Change it on air

- Change a field and click **Apply**: the page on screen takes the new text.
- Choose another page: the old graphic stays until the new one has loaded and has something
  to show. If the new one cannot be loaded, the old one stays and the tile shows
  **Source error · Retry**.

## Make a template

Write a normal page with a clear background. Mixora calls these functions if the page has them:

| Function | Called |
|---|---|
| `update(text)` | Before the first picture and when a field changes. `text` is JSON, such as `{"name":"Ada"}` |
| `play()` | When the graphic goes on air |
| `next()` | When someone clicks **Next** |
| `stop()` | When it is taken off |

After `stop()` the page should be ready to `play()` again. Sizes in `vw` and `vh` fit every
output. Start from the example, which is a complete template.

From a script, use the API's [`set_graphic`](../api.md#html-graphics).
