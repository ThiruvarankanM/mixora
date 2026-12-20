# Hosted 1080p60 stability runs

All four endurance runs **failed** the zero-missed-Program-frames target. The
GitHub macOS 15 virtual machines are useful for regression testing. They have
not been qualified as production reference hardware.

| Revision and run | Rendered | Missed | Mean render time | Completed fades |
|---|---:|---:|---:|---:|
| [a043f2a](https://github.com/ThiruvarankanM/mixora/actions/runs/50378647668) | 275,836 | 588,501 | 18.73 ms | 2,878 |
| [3c38da0](https://github.com/ThiruvarankanM/mixora/actions/runs/50379672229) | 262,044 | 602,361 | 18.75 ms | 2,878 |
| [5469ca2](https://github.com/ThiruvarankanM/mixora/actions/runs/50450795068) | 349,051 | 515,265 | 15.64 ms | 2,878 |
| [9f36041](https://github.com/ThiruvarankanM/mixora/actions/runs/50495389848) | 434,045 | 430,235 | 12.25 ms | 2,878 |

The first three runs played four separate looping clips with periodic flashes and
a separate tone track, switched every five seconds and mixed two overlays.
Each run recorded MP4 and transmitted to a loopback FFmpeg RTMP receiver. Counters
include startup and shutdown. The files finalized in all four runs. The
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

## Decoded delivery on 5469ca2

After the input upload change, Program still missed 59.6% of frame slots.
The MP4 contained 348,955 video frames over 14,402.39 seconds with a longest
gap of 293 ms. Both decoded MP4 timelines were strictly increasing.

The receiver captured 348,952 video frames over 14,402.16 seconds. Its longest
video gap was 341 ms. There were 12,583 repeated video timestamps, 85,660
repeated audio timestamps and 24 backwards audio timestamps. This measurement
includes the FFmpeg receiver remux. It does not isolate the origin of the
timestamp errors. Only 11,770 recording markers and 11,730 receiver markers
could be paired. A/V sync remains unverified.

## Decoded delivery on 9f36041

The fourth run used a flash and tone embedded together in the center overlay.
The recording contained 433,293 video frames and the receiver captured
433,291. Neither output had backwards timestamps. The receiver had two
repeated video timestamps. Only 10,376 recording markers and 10,387 receiver
markers could be paired. Missing frames and a 366 ms recording gap prevent a
reliable drift estimate.

## Motion diagnostics

Run `gh workflow run soak.yml -f profile=motion` for 90 seconds of moving
test patterns and the audiovisual overlay. The default `acceptance` profile
runs for four hours. Both retain the zero-drop criterion. A short run
cannot satisfy the four-hour check.

The [first motion run](https://github.com/ThiruvarankanM/mixora/actions/runs/50578284713)
on 3ef817b completed 17 fades. It rendered 3,135 frames and missed 2,452.
Both decoded timelines increased strictly, but only 77 marker pairs
survived in each output.
