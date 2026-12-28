# Fill other screens and build a multiview

Mixora can fill up to four of your computer's displays, each with its own picture:
a projector with Program, a stage monitor with one camera, and a wall screen with
everything at once.

## Fill a display

1. Click **Screens** in the top bar.
2. Pick what the screen shows: Program, Preview, Multiview, Black or any input.
3. Pick a display beside it. The picture fills that display.

Press Escape on that display, or choose **Off**, to close it. The rest of Mixora
keeps running. A display that isn't connected opens as an ordinary window instead.

## Set up the multiview

The multiview puts many pictures on one screen. A red border marks what is on
Program and a green border marks what is on Preview.

1. Click **Screens** and find **Multiview**.
2. Pick a layout, from 4 to 16 pictures.
3. Leave **Fill automatically** on for Preview, Program and then every input in order.
   Turn it off to choose each place yourself, including a clock or an empty place.
4. Turn **Names** and **Audio meters** on or off.

## Send a picture to another program

Programs on your network that understand Open Media Transport (OMT) can receive
Program, Preview, the multiview or any single input, with very little delay.

1. Click **Screens** and find **Send over the network (OMT)**.
2. Tick what you want to send.
3. In the other program, pick the source: it is called **Mixora** and what it shows,
   after this computer's name, such as `STUDIO (Mixora Program)`.

Program comes with the sound of the master bus, and an input with its own sound before
its fader. Preview and the multiview are silent. A picture costs almost nothing until a
program connects to it.

- Anyone on your network can receive what you tick. OMT has no passwords.
- Your firewall must let Mixora in, on ports 6400 to 6600.
- Renaming an input that you send disconnects the programs that receive it, because the
  name of the source changes with it.
- A second input with the same name gets its number added.
- Give it a wired network: one 1080p60 picture can need more than 100 Mbit/s for each
  program that receives it.

## Good to know

- Places are numbered from the top left. Large pictures come first.
- Displays are off when you open a show, so a picture never appears on a projector
  by surprise. What each screen shows is saved.
- OMT outputs are off too when you open a show, so nothing is sent by surprise.
- Removing an input leaves its place in the multiview empty, and turns a screen that
  showed it black.
- Triggers and scripts can switch screens too: see `set_screen`,
  `set_multiview` and `set_omt_output` in the [API](../api.md#multiview).
