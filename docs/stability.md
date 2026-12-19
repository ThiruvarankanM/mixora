# Hosted 1080p60 stability runs

Both four-hour checks **failed** the zero-missed-Program-frames target. The
GitHub macOS 15 virtual machines are useful for regression testing. They have
not been qualified as production reference hardware.

| Revision and run | Rendered | Missed | Mean render time | Completed fades |
|---|---:|---:|---:|---:|
| [a043f2a](https://github.com/ThiruvarankanM/mixora/actions/runs/50378647668) | 275,836 | 588,501 | 18.73 ms | 2,878 |
| [3c38da0](https://github.com/ThiruvarankanM/mixora/actions/runs/50379672229) | 262,044 | 602,361 | 18.75 ms | 2,878 |

Each server played four separate looping clips with periodic flashes and
a separate tone track, switched every five seconds and mixed two overlays.
It recorded MP4 and transmitted to a loopback FFmpeg RTMP receiver. Counters
include startup and shutdown. Both files finalized in both runs. The two
runs used separate hosts, so differences cannot be attributed to a single
code change. At 60 fps the entire frame budget is 16.67 ms. The render timer
excludes source upload and command processing.

## Decoded delivery on 3c38da0

| Output | Duration | Video frames | Longest video gap | Repeated video timestamps | Repeated audio timestamps |
|---|---:|---:|---:|---:|---:|
| MP4 | 14,403.95 s | 261,960 | 526 ms | 0 | 0 |
| RTMP receiver FLV | 14,403.61 s | 261,958 | 832 ms | 13,330 | 2,324 |

Neither decoded timeline ran backwards. Only 9,297 flashes could be paired
with audio in each output. The independent looping tracks and missing
markers make matching ambiguous. The nearest-pulse offsets cannot establish
absolute lip sync or bound drift. Preserve the original counters and use
numbered, synchronized audiovisual fixtures for production acceptance.
