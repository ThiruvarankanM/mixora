# Start, save and reopen a show

## Start a new show

Click **New…**, pick a template, the picture size and the frame rate, then click
**Create**.

| Template | What you get |
| --- | --- |
| Basic | Color bars and black |
| Interview | Two cameras, side by side, a name and a countdown |
| Presentation | Slides, a speaker camera, both together, a name and a countdown |
| Sports | Three cameras, a scoreboard, a name and a countdown |

Pick a device for each camera, or choose later: a camera without a device shows
its name until you click **Source** on its tile and pick one. Its place in the
layouts stays. Set the slides the same way, for example to a PDF.

**Start from my own show file…** opens a copy of any show, so one good setup can
be your template. **Save** then asks for a new file and leaves the original alone.

A new show replaces the current one and stops its outputs, so save first.

## Choose the picture size and frame rate

Pick them when you make the show: they stay the same for its Program, recordings and
streams. Inputs of any other size or rate are fitted to them.

- **1080p** suits most streams. **4K** has four times the pixels, so it needs a fast
  graphics card and about four times the bitrate. Watch **Dropped** in
  [Health](health.md) while you rehearse.
- **50** or **25** frames per second suit countries with 50 Hz mains power, where lamps can
  flicker in other rates. **59.94**, **60**, **29.97** or **30** suit 60 Hz countries.
  **23.976** and **24** look like film.
- **Vertical** suits phones.

A show file can hold other sizes, up to 8192 pixels on a side, and other rates. Change
`format` in the file, or in the one you start a [server](server.md) with:

```json
"format": { "width": 7680, "height": 4320, "frame_rate": { "num": 60000, "den": 1001 } }
```

## Save and reopen

Click **Save** or **Save As…** in the top bar. Click **Open…** to load a show, or
start Mixora with `mixora show.json`.

The file keeps your inputs, their placement and audio settings, what is on
Preview and Program, and the overlays. It does not keep stream keys or whether
you were recording.

Opening a show replaces the current one and stops its outputs. If the file is
damaged, Mixora shows an error and keeps the current show running.

Clips and images are not copied into the show file. Files in the same folder as
the show, or in folders inside it, are remembered from there, so you can move the
whole folder. Keep other files where they were.

## Find missing files

If a clip or image has moved, **Missing media** opens with the show.

- **Look in a folder…** searches that folder and everything inside it for files
  with the same names. If two have the same name, the one whose folders match best
  is used.
- **Locate…** picks one file by hand, also one with another name.
- **Later** closes the window. **Missing files** in the top bar brings it back.

Each file is replaced everywhere the show uses it. Save the show to keep that.

## Take a show to another computer

Click **Bundle…** and name a new folder. Mixora saves the show there as
`show.json`, with a copy of its files in `media`. Copy or zip the folder, then
open its `show.json` on the other computer. The running show goes on unchanged.

Files that are missing are counted in the message in the top bar. A web graphic
brings along the files in its own folder that its page, styles and scripts name in
full; check pages that build file names while they run. These stay behind:

- fonts installed on your computer
- pages of Browser inputs
- cameras, screens and sound devices: pick them again
- stream keys

If the copy fails, for example because the disk is full, pick another new folder.

The file is plain JSON, so it works well with Git and can be edited by hand.
