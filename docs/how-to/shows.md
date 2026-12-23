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

## Save and reopen

Click **Save** or **Save As…** in the top bar. Click **Open…** to load a show, or
start Mixora with `mixora show.json`.

The file keeps your inputs, their placement and audio settings, what is on
Preview and Program, and the overlays. It does not keep stream keys or whether
you were recording.

Opening a show replaces the current one and stops its outputs. If the file is
damaged, Mixora shows an error and keeps the current show running.

Clips and images are not copied into the show. Keep those files where they were.

The file is plain JSON, so it works well with Git and can be edited by hand.
