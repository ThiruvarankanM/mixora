# Record, stream, and save snapshots and clips

You can record and stream at the same time. Both use Program and the master
audio mix, or [other buses](audio.md#make-a-second-mix), each on a track of its own.

## Record

1. Click **⏺ Record** and choose a format:
   - **H.264** for sharing, as MP4, MOV or MKV.
   - **ProRes** for editing, as MOV. The files are much larger.
2. Choose where to save.
3. Click **■ Stop recording**.
4. Wait for **Saved** in the top bar before opening or moving the file.

You can start the next recording while the last one is still saving.
**Save failed** means the file could not be finished, for example because the disk is full.

## Check a recording after stopping

Open the **Saving**, **Saved** or **Save failed** menu beside **Record** to see files
still being finished and the last 32 results, including recordings of single inputs.
A failed save says why.

## Record each input

Recording every camera to its own file lets you cut the show again later.

1. Click **Record inputs** and choose **H.264** or **ProRes**.
2. Tick each input to record, or click **Record all**. The first time, choose a folder.
3. Untick an input to stop it, or click **Stop all**. Wait for **Saved** as above.

An input is recorded whether it is on air or not. The picture is what the input would
look like on air alone, at the show's size. The sound is as it came in, so the fader,
mute and effects do not change it. Other inputs and the main recording go on when one
recording stops. Every recording takes some of your computer's video encoder, so try
all of them together before the show.

The `start_input_recording` and `stop_input_recording` actions do the same from the
[API](../api.md), a key binding or a [trigger](scenes.md).

## Take a snapshot

Click **Snapshot** to save the Program picture as a PNG. The first time, choose a folder;
after that every click saves at once. Right-click the button to change the folder.

The `snapshot` action does the same from the [API](../api.md), a key binding or a
[trigger](scenes.md). It takes a file name ending in `.png` or `.jpg`, and replaces a file
that already has that name.

## Save a clip of what just happened

Like a dashcam, Mixora can keep the last moments of Program in memory, so you can save
something after it happened, without recording the whole show.

1. Click **Replay** and choose how much to keep, from 30 seconds to 5 minutes.
2. When something worth keeping happens, click **Save clip** and choose how much of it
   to save. Clips are MP4 files in the same folder as snapshots.
3. To stop keeping, click **Save clip**, then **Turn replay off**.

A clip can start up to two seconds early, because video can only be cut at certain
frames. Replay is off each time you open Mixora.

The `set_replay` and `save_clip` actions do the same from the [API](../api.md), a key
binding or a [trigger](scenes.md). `save_clip` can also write MOV and MKV.

## Stream

1. Click **Stream**.
2. Enter each server address with its stream key, one per line:
   - `rtmp://server/app/stream-key`. `rtmps://` is the encrypted version.
   - `srt://server:9000`. Add `?passphrase=…` (10 to 79 characters) to encrypt it, and
     `&streamid=…` if the server asks for one.
   - `https://server/path token` for a WHIP server, which passes the show to browsers over
     WebRTC with little delay. The token comes after a space; leave it out if the server
     gave you none. Use `http://` only on your own network, as anyone on the way can read
     the token.
   - `/var/www/live/show.m3u8`, or any other path that ends in `.m3u8`, to host the stream
     yourself. See [Host the stream yourself](#host-the-stream-yourself).
3. Click **Go live**.

The button shows how many destinations are receiving, such as `2/3 sending`.
Hover over it to see each one. If one fails, the others continue. "Sending"
means data is leaving your computer, so also check the picture on the
streaming site.

Stream keys are never saved in the show file, so enter them again after a restart.

### Host the stream yourself

Give a path that ends in `.m3u8`, in a folder that your web server hands out. Mixora writes
the show there as HLS: a playlist, and next to it pieces of four seconds each. It keeps the
last ten pieces, about 30 MB in all, and removes those of the previous stream when a new one starts.
The folder must exist.

Viewers open the address of the playlist, such as `https://example.com/live/show.m3u8`, in
Safari, a recent Chrome or VLC, or on a page of yours with an HLS player. They see the show
about 10 to 20 seconds late, and any number can watch, as they only download files.

- Let your web server send `.m3u8` as `application/vnd.apple.mpegurl` and `.ts` as `video/mp2t`.
- Tell it not to cache the playlist (`Cache-Control: no-cache`), which changes every four seconds.
- Allow other sites to read the files (`Access-Control-Allow-Origin`) if the player is on one.
