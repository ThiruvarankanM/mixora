# Record, stream and take snapshots

You can record and stream at the same time. Both use Program and the master audio mix.

## Record

1. Click **● Record** and choose a format:
   - **H.264** for sharing, as MP4, MOV or MKV.
   - **ProRes** for editing, as MOV. The files are much larger.
2. Choose where to save.
3. Click **■ Stop recording**.
4. Wait for **Saved** in the top bar before opening or moving the file.

You can start the next recording while the last one is still saving.
**Save failed** means the file could not be finished, for example because the disk is full.

## Take a snapshot

Click **Snapshot** to save the Program picture as a PNG. The first time, choose a folder;
after that every click saves at once. Right-click the button to change the folder.

The `snapshot` action does the same from the [API](../api.md), a key binding or a
[trigger](scenes.md). It takes a file name ending in `.png` or `.jpg`, and replaces a file
that already has that name.

## Stream

1. Click **Stream**.
2. Enter each server address with its stream key, one per line:
   - `rtmp://server/app/stream-key`. `rtmps://` is the encrypted version.
   - `srt://server:9000`. Add `?passphrase=…` (10 to 79 characters) to encrypt it, and
     `&streamid=…` if the server asks for one.
3. Click **Go live**.

The button shows how many destinations are receiving, such as `2/3 sending`.
Hover over it to see each one. If one fails, the others continue. "Sending"
means data is leaving your computer, so also check the picture on the
streaming site.

Stream keys are never saved in the show file, so enter them again after a restart.
