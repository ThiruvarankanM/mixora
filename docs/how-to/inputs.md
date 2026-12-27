# Add cameras, clips and web pages

An input is anything you can put on screen or hear. Mixora has no input limit;
your computer's speed decides how many you can run.

1. Click **+ Add input** at the bottom of the window.
2. Choose the type and pick a file, page address or device.

| Type | Good to know |
|---|---|
| Color bars, Black | Useful for testing and as a safe shot |
| Image | PNG, JPG and WebP. Animated GIFs play in a loop |
| PDF or slides | PDF, PowerPoint and OpenDocument files, one page at a time. See below |
| Image sequence | Pick the first numbered file, such as `frame-0001.png`. Plays at 30 fps |
| Video | MP4, MOV, MKV, WebM, AVI or M4V. Starts paused |
| Audio file | WAV, MP3, FLAC, OGG, Opus, M4A or AAC. Starts paused |
| Playlist | Pick several videos, sounds and pictures at once. Starts paused. See below |
| Web page | Needs Chrome, Edge, Chromium or Brave. Transparent pages stay transparent |
| Network stream | RTSP cameras, RTMP, SRT and HLS (`https://….m3u8`). See below |
| OMT | A camera or program that sends with Open Media Transport on your network. See below |
| Guest | Someone who joins from a browser, or your phone as a camera. See [guests](guests.md) |
| Screen, Window | One of this computer's screens, or a window of another program. See below |
| Camera, Audio device | **System default** uses the computer's current device |

Videos, sequences, audio files and playlists have play/pause, loop and restart buttons on
their tile. To jump to an exact time, use the API's `seek` action.

## Name a backup

If a camera or stream fails while it is on air, Mixora can switch to another input by itself.

1. Click **Edit** on the input.
2. Under **If it fails on air, show**, pick the backup, such as a second camera or
   a "Back soon" picture, and click **Apply**.

The backup takes over on Program and on overlays, and a message says so. A backup clip
starts to play. A backup can have its own backup.

Mixora does not switch back by itself, as a loose cable may fail again: check the
picture, then switch as usual. While the input is failing, putting it on air shows its
backup. An input drawn as a layer of another input is not replaced.

A stream counts as failed when it is closed or sends nothing for 10 seconds, a camera or
microphone after 5 seconds.
Triggers can react to `backup_took_over`.

## Playlists

A playlist plays its files one after another as a single input, like a music
player. Its tile shows which file is on, such as **2 / 5**.

- Click the number to jump to another file, or **⏪** and **⏩** to go back and on.
- With loop on, the list starts over after the last file. Otherwise the last
  picture stays and the list stops. Press play to start it again.
- Click **Edit** to add, remove and reorder files, turn on **Shuffle**, or set how
  long pictures stay. The file that is playing goes on if you keep it in the list.

Shuffle plays every file once before any comes back. A file that cannot be
opened is skipped.

Triggers can react to a playlist: `playlist_item_changed` when another file starts,
and `playlist_ended` when the last one is over.

## PDF pages and slides

Pick a PDF, or a presentation (`.pptx`, `.ppsx`, `.ppt`, `.pps` or `.odp`). Mixora shows a
presentation with the help of [LibreOffice](https://www.libreoffice.org/), which is free and
must be installed on the same computer. PowerPoint is not needed. Opening one takes some
seconds; turning its slides afterwards is as fast as in a PDF.

Slides are still pictures: animations, transitions, films and sound do not play. Text can look
different when a font is missing on this computer. To be sure of the looks, or for Keynote and
Google Slides, export the slides as a PDF and add that. To show a presentation with its
animations, [capture its window](#screens-and-windows).

The tile shows which page is on, such as **3 / 12**.

- **⏪** and **⏩** turn the page, also while the input is on Program. The old page
  stays until the new one is drawn.
- Drag the page number, or double-click it and type, to jump to a page.
- The show file remembers the page.

Links, films and animations in the file do not play. Files that need a password
to open cannot be shown. To turn pages from a trigger, a MIDI pad or another
program, use the actions `next_item`, `previous_item` and `set_item`.
Triggers can react to `page_changed`.

## Screens and windows

Use this to show a presentation, a game or a browser that runs on the same computer.
**Screen** shows everything on it, with the mouse pointer. **Window** shows one window,
also while others cover it. A minimized window keeps its last picture or stays empty.

- **macOS** asks for permission the first time. Allow Mixora under System Settings,
  Privacy & Security, Screen & System Audio Recording, then start Mixora again.
- **Linux with Wayland** does not let programs list windows. Mixora opens the
  system's own window to choose from, every time the input opens. This needs the
  package `gstreamer1.0-pipewire`.

Mixora finds a window again by its program and title, or else takes another window of the
same program. If the picture looks cut off or small after you change a window's size, pick
the window again under **Source**.

Showing the screen that Mixora itself is on repeats the picture inside itself. Sound is not
part of the capture; add it as an audio device.

## Network streams

Choose **Network stream** and enter the address your camera or sender gives you:

| Kind | Address |
|---|---|
| IP camera | `rtsp://user:password@192.168.1.20/stream1` |
| SRT, Mixora calls the sender | `srt://192.168.1.30:9000` |
| SRT, Mixora waits for the sender | `srt://:9000?mode=listener` |
| RTMP | `rtmp://server/app/name` |
| HLS | `https://example.com/live/index.m3u8` |
| OMT, the other computer's address | `omt://192.168.1.40:6400` |

If a stream stops for ten seconds, its tile shows an error and Mixora reconnects by itself.

The address is saved in the show file, including any password in it. Take care who you
share that file with.

## OMT sources

[Open Media Transport](https://www.openmediatransport.org) sends video between programs on
one network with very little delay. Open **OMT** in the add menu, wait for the names to
appear, and click one. The sender is told while its picture is in Preview or Program, so its
tally light works.

- macOS asks once whether Mixora may find devices on the local network. Without it no names
  appear.
- Names only work inside one network. For a source elsewhere, enter `omt://`, its address
  and its port under **Network stream**.
- A sender that tells Mixora to go to another address is not followed.

## Resize, crop or remove an input

Click **Edit** on the tile, change the values and click **Apply**.

- X and Y move the picture. 0 is the center; 0.5 is half an output width or height.
- Zoom 1 fills the output. Rotation is in degrees.
- **Reset placement** puts everything back.

An input that is on Program or an overlay must be taken off before you can remove it.

## Show something else on an input

Click **Source** on the tile and pick the replacement. This works on air: if a camera
dies, put a clip in its place. The old picture stays until the new one is ready.
The name, placement, colours, sound settings, layers and scenes stay as they were.

Triggers and other programs use the action `set_source`.

## When a source fails

The tile shows **Source error · Retry**. Hover over it for the reason. Fix the
file or cable, then click it. Cameras, screens, windows, audio devices and network streams
also retry by themselves every five seconds, except screens and windows on Wayland. The rest of the show keeps running.
