# Put names and text on screen

## Add a title

1. Click **+ Add input → Title → Name and role**.
2. Click **Edit** on its tile and type the real name and role.
3. Click **Apply**.
4. Under **Overlays**, choose the title on a free channel to show it over Program.
   Choose **Off** to take it away. There is always one more free channel at the end.

You can change a title while it is on air. The old text stays until the new text is ready.

## Make its parts come on one by one

1. Click **+ Add input → Title → Name and role, animated**, or open **Edit** on any title
   and click **Animate**. Bars are wiped in and texts rise, one after another.
2. To change one item, click its effect, such as **Rises**, and choose another. **Waits** is
   how long after the title goes on air it starts, and **Takes** is how long it moves.
3. Click **Apply** and put the title on an overlay channel or on Program.

When you turn its overlay channel off, the parts leave the way they came, last one first.
The channel's own effect is not used for a title like this. A cut to another
input takes it off Program at once. Preview shows it finished.

**No animation** makes all of it stand still again.

## Animate it on and off as one picture

1. Open **Overlays**, choose the channel, then **Comes on**.
2. Click an effect, such as **Wipe**, and set how long it takes.
3. Do the same under **Goes off**. It plays backwards, so a title that slid in slides
   back out the same way.

This belongs to the channel, so it works for logos and cameras too. An input with
**Heard only while on Program** on fades its sound along with the picture. Set 0 ms for no effect.

## Show a countdown, stopwatch, clock or score

**+ Add input → Title** also has **Countdown**, **Clock** and **Scoreboard**.

- Press **▶** on the title's tile, or **Start** in the browser remote, to start its timer.
  Press it again to pause. **⏮** or **Reset** goes back to the start.
- To change the length, or count up instead of down, click **Edit** and change **Timer**.
  A stopwatch with length 0 never ends.
- To change a score, click **Edit**, type the new number and click **Apply**.

Any text can show the time. Mixora replaces these parts and leaves the rest as you typed it:

| Type | Shows |
|---|---|
| `{timer}` | The title's timer, such as 4:57 |
| `{time}` | The time of day, such as 19:30 |
| `{time:seconds}` | 19:30:07 |
| `{time:12}` | 7:30 PM |

To make something happen when a countdown ends, or at a time of day, see
[scenes](scenes.md#act-on-time).

## Run news along the bottom

1. Click **+ Add input → Title → Ticker**, then **Edit** on its tile.
2. Type one message on each line and click **Apply**.
3. Put the title on an overlay channel. The messages come in from the right and start over
   when all have passed. In Preview they stand still.

**Speed** is how many screen widths the text moves in a second. **X** and **Width** set the
part of the screen it runs through, for example to leave room for a logo. You can change the
messages on air, but the text may jump to another place when you do.

**+ Ticker** in the same window adds one to any title.

## Change the design

In the same **Edit** window:

- **+ Text**, **+ Timer**, **+ Clock**, **+ Box** and **+ Image…** add more. Later items are in front.
- **X** and **Y** are fractions of the screen: 0 is the left or top edge, 0.5 the middle.
- **Left**, **Center** and **Right** choose which part of the text sits at X.
- An image, such as a logo, keeps its shape inside **Width** and **Height**. Click its
  file name to choose another. If the file is missing, the old picture stays on screen.
- Click a colour swatch to change the colour or how see-through it is.

Titles are saved in the show file. To fill text from a
spreadsheet or web address, see [data](data.md). To change text from another program, such as a script
that knows the score, use the API's [`set_title`](../api.md#titles).

## Share a design

1. Click **Edit** on the title's tile, then **Save as a file…**. You get one
   `.mixora-title` file with the design, its text and its pictures inside.
2. Send the file to anyone, or put it on a website for others to download.
3. They click **+ Add input → Title from a file…** and choose it. Its pictures are put in
   a folder beside the file, so keep the two together.

Pictures chosen by a [data](data.md) field, such as `logos/{Team}.png`, are not included.
Mixora tells you how many pictures are missing.

A title file can only add text, shapes and pictures. It cannot run anything, and Mixora
refuses one that holds other kinds of files.

### The file format

The format is open, so other programs can write these files too. It is JSON:

```json
{
  "format": "mixora-title",
  "version": 1,
  "name": "Name and role",
  "title": { "items": [ … ] },
  "pictures": { "logo.png": "<the file as Base64>" }
}
```

- `title` is the same as in the API's [`set_title`](../api.md#titles). An image item's
  `path` is a name in `pictures`.
- Picture names are plain file names that end in `png`, `jpg`, `jpeg`, `gif`, `webp` or `bmp`.
- The whole file is at most 64 MB.
- Mixora refuses a `version` it does not know.

For designs made as web pages, see [HTML graphics](graphics.md).

To show a title automatically when someone goes on air, see [scenes](scenes.md).
