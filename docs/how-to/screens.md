# Fill other screens and build a multiview

Mixora can fill up to four of your computer's displays, each with its own picture:
a projector with Program, a stage monitor with one camera, and a wall screen with
everything at once.

## Fill a display

1. Click **Screens** in the top bar.
2. Pick what the screen shows: Program, Preview, Multiview, Black or any input.
3. Pick a display beside it. The picture fills that display.

Press Escape on that display, or choose **Off**, to close it. The rest of Mixora
keeps running.

## Set up the multiview

The multiview puts many pictures on one screen. A red border marks what is on
Program and a green border marks what is on Preview.

1. Click **Screens** and find **Multiview**.
2. Pick a layout, from 4 to 16 pictures.
3. Leave **Fill automatically** on for Preview, Program and then every input in order.
   Turn it off to choose each place yourself, including a clock or an empty place.
4. Turn **Names** and **Audio meters** on or off.

## Good to know

- Places are numbered from the top left. Large pictures come first.
- Displays are off when you open a show, so a picture never appears on a projector
  by surprise. What each screen shows is saved.
- Removing an input leaves its place in the multiview empty, and turns a screen that
  showed it black.
- Triggers and scripts can switch screens too: see `set_screen` and `set_multiview`
  in the [API](../api.md#multiview).
