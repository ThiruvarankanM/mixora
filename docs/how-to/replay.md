# Show instant replays

Mixora can record up to eight cameras at once and play any moment again, slowly,
backwards or from several angles, while it goes on recording.

## Record the cameras

1. Click **Instant replay** next to the transition buttons.
2. Tick the cameras to record. They become camera 1, 2, 3 and so on, in this order.
3. Click **Choose a folder…**. Mixora makes a new folder in it for each recording.
4. To spread the work over several disks, click **Own folder…** beside a camera.
5. Click **Start recording**.

One camera in 1080p at 60 frames per second needs roughly 50 GB an hour, so use a fast disk
with enough room. If a disk fails or is full, that camera stops and the others go on.

Each recorded camera also takes about half a processor core to a whole one. On an Apple M5 laptop,
eight looping 1080p60 videos were recorded while four of them replayed at half speed. That took
about six cores and dropped no frames in a short test.

## Play a moment

1. Click **+ Add replay input**. It is an input like any other: put it in Preview and cut to it.
2. When something happens, click **Last 5 s**, **Last 10 s** or **Last 20 s**. For an exact
   moment, click **Mark in** where it begins and **Mark out** where it ends.
3. Click **Play** beside the moment in the list. It stops on its last picture.

Drag the slider to look for a moment yourself. **Frame back** and **Frame on** move one
picture at a time, and the speed beside them can be slow, fast or backwards. Marks
go where the slider is. **Follow live** returns to what is being recorded.

## Show several angles

Click an angle to show that camera, **1 + 2** for two side by side, or **Quad** for up to
four at once. The angles stay in step, so you can change them while a moment plays.

For two replays at the same time, add a second replay input and pick it in the window.

## Keep the list in order

- Click **Edit** to change where a moment begins and ends, its camera and its speed,
  and to give it a note, tags or a folder.
- Drag a moment to another place in the list, or onto a folder to put it there.
- Click a folder to see only its moments, or type a tag or a word of a note to find them.
- **Play these in order** plays all moments you see, one after another.

## Make a highlight video

1. Give the best moments the same folder, such as `Highlights`, and click that folder.
2. Drag them into the order you want. **Play these in order** shows the result.
3. Click **Export these…** and choose a file. It can end in `.mp4`, `.mov` or `.mkv`.

The video has the camera and speed of each moment. A moment that shows
"The angles in use" gets the angles of the replay input. You can go on with the show, record and
play replays while the video is written. **Stop export** gives it up and leaves no file,
and so does closing Mixora.

While cameras are being recorded, the export goes no faster than the video plays, and slower when
the computer is busy, so that it does not take pictures from the cameras. After **Stop recording**
it goes as fast as it can.

## Control it from a browser

Open the [browser remote](remote.md#browser-remote) and unfold **Instant replay**. It
starts and stops the recording, marks and plays moments, and has the speed, the angles and
the slider. To edit, sort or export moments, use the Mixora window.

## Use a second computer for replays

Recording many cameras takes processor time and disk speed. A second Mixora can do that work
and send its picture to the main one:

1. Connect the cameras to the second computer as well, and record them there as above.
2. On the main computer, add a [network stream](inputs.md) with the address
   `srt://:9000?mode=listener`. This input is the replay.
3. On the second computer, put the replay input on Program. Then stream to
   `srt://<address of the main computer>:9000`.
4. Play moments on the second computer, or in its browser remote from any other device. The
   main computer cuts to the replay like to any other input.

The firewall of the main computer must let UDP port 9000 in. The picture arrives a little
later than it was sent. Replays have no sound, so keep the sound of the cameras on the main computer.

This was tested with two Mixoras on one computer, not yet with two computers.

## Good to know

- Replays and highlight videos have no sound yet.
- The list of moments is not saved with the show. It is cleared when you start another
  recording or close Mixora. The camera files stay until you delete them.
- `camera-1.mjpeg` and the other files hold JPEG pictures, which many video players can open.
- **Replay** at the top is something else: it keeps the last minutes of Program, to
  [save as clips](record-and-stream.md).

Everything here also works from the [API](../api.md#instant-replay), a key or a MIDI button.
