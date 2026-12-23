# Add cameras, clips and web pages

An input is anything you can put on screen or hear. Mixora has no input limit;
your computer's speed decides how many you can run.

1. Click **+ Add input** at the bottom of the window.
2. Choose the type and pick a file, page address or device.

| Type | Good to know |
|---|---|
| Color bars, Black | Useful for testing and as a safe shot |
| Image | PNG, JPG and WebP. Animated GIFs play in a loop |
| Image sequence | Pick the first numbered file, such as `frame-0001.png`. Plays at 30 fps |
| Video | MP4, MOV, MKV, WebM, AVI or M4V. Starts paused |
| Audio file | WAV, MP3, FLAC, OGG, Opus, M4A or AAC. Starts paused |
| Web page | Needs Chrome, Edge, Chromium or Brave. Transparent pages stay transparent |
| Network stream | RTSP cameras, RTMP, SRT and HLS (`https://….m3u8`). See below |
| Camera, Audio device | **System default** uses the computer's current device |

Videos, sequences and audio files have play/pause, loop and restart buttons on
their tile. To jump to an exact time, use the API's `seek` action.

## Network streams

Choose **Network stream** and enter the address your camera or sender gives you:

| Kind | Address |
|---|---|
| IP camera | `rtsp://user:password@192.168.1.20/stream1` |
| SRT, Mixora calls the sender | `srt://192.168.1.30:9000` |
| SRT, Mixora waits for the sender | `srt://:9000?mode=listener` |
| RTMP | `rtmp://server/app/name` |
| HLS | `https://example.com/live/index.m3u8` |

If a stream stops for ten seconds, its tile shows an error and Mixora reconnects by itself.

The address is saved in the show file, including any password in it. Take care who you
share that file with.

## Resize, crop or remove an input

Click **Edit** on the tile, change the values and click **Apply**.

- X and Y move the picture. 0 is the center; 0.5 is half an output width or height.
- Zoom 1 fills the output. Rotation is in degrees.
- **Reset placement** puts everything back.

An input that is on Program or an overlay must be taken off before you can remove it.

## When a source fails

The tile shows **Source error · Retry**. Hover over it for the reason. Fix the
file or cable, then click it. Cameras, audio devices and network streams also retry by
themselves every five seconds. The rest of the show keeps running.
