# Hosted 1080p60 stability runs

The first six endurance runs **failed** the zero-missed-Program-frames target. The
GitHub macOS 15 virtual machines are useful for regression testing. They have
not been qualified as production reference hardware.

| Revision and run | Rendered | Missed | Mean render time | Completed fades |
|---|---:|---:|---:|---:|
| [a043f2a](https://github.com/ThiruvarankanM/mixora/actions/runs/50378647668) | 275,836 | 588,501 | 18.73 ms | 2,878 |
| [3c38da0](https://github.com/ThiruvarankanM/mixora/actions/runs/50379672229) | 262,044 | 602,361 | 18.75 ms | 2,878 |
| [5469ca2](https://github.com/ThiruvarankanM/mixora/actions/runs/50450795068) | 349,051 | 515,265 | 15.64 ms | 2,878 |
| [9f36041](https://github.com/ThiruvarankanM/mixora/actions/runs/50495389848) | 434,045 | 430,235 | 12.25 ms | 2,878 |
| [e3ee919](https://github.com/ThiruvarankanM/mixora/actions/runs/50580273657) | 450,442 | 413,830 | 11.72 ms | 2,878 |
| [74b3304](https://github.com/ThiruvarankanM/mixora/actions/runs/51165851257) | 536,890 | 327,397 | 1.91 ms | 2,878 |

The first three runs played four separate looping clips with periodic flashes and
a separate tone track, switched every five seconds and mixed two overlays.
Each run recorded MP4 and transmitted to a loopback FFmpeg RTMP receiver. Counters
include startup and shutdown. The files finalized in all six runs. The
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

## Decoded delivery on e3ee919

The recording contained 448,396 video frames and the receiver captured 448,629.
Program missed 47.9% of slots. Only 9,081 and 9,089 audiovisual markers paired
respectively, leaving long-term sync unverified.

## Decoded delivery on 74b3304

At the final diagnostics sample, 306,916 of 327,381 expired slots were
already lost at wake-up. Command processing accounted for 51, media for
15,172 and rendering for 5,242. Shutdown added another 16 misses. This
breakdown identifies when the deadlines passed, without identifying the
cause of a delayed wake-up.

| Output | Decoded frames | Longest video gap | Repeated video timestamps | Paired markers |
|---|---:|---:|---:|---:|
| MP4 | 519,870 | 271.5 ms | 3 | 9,320 |
| Receiver FLV | 520,982 | 311 ms | 1,081 | 9,306 |

The MP4 finalized. Both outputs lost enough markers to make a drift
estimate unreliable. A successful finalization alone cannot establish
continuous delivery.

## Motion diagnostics

Run `gh workflow run soak.yml -f profile=motion` for 90 seconds of moving
test patterns and the audiovisual overlay. The default `acceptance` profile
runs for four hours. Both retain the zero-drop criterion. A short run
cannot satisfy the four-hour check.

The [first motion run](https://github.com/ThiruvarankanM/mixora/actions/runs/50578284713)
on 3ef817b completed 17 fades. It rendered 3,135 frames and missed 2,452.
Both decoded timelines increased strictly, but only 77 marker pairs
survived in each output.

| Motion run | Rendered | Missed | Mean media preparation | Mean render |
|---|---:|---:|---:|---:|
| [e3ee919](https://github.com/ThiruvarankanM/mixora/actions/runs/50579547778) | 2,759 | 2,858 | Unmeasured | 11.94 ms |
| [f2a0a57](https://github.com/ThiruvarankanM/mixora/actions/runs/51159672965) | 3,949 | 1,635 | 11.32 ms | 3.15 ms |
| [0874bb7](https://github.com/ThiruvarankanM/mixora/actions/runs/51160500623) | 3,436 | 2,163 | 0.90 ms | 2.18 ms |

The last two runs used numbered source frames. On 0874bb7 only 54 marker
pairs survived in each output. Lower average processing times alone did
not ensure continuous delivery.

## Capacity measurements

Run `gh workflow run soak.yml -f profile=capacity` on GitHub. The job
first measures six eight-second intervals without starting Mixora. The
spin control briefly consumes a hosted CPU core. The job then starts a
single headless engine and measures seven 12-second windows, allowing
two seconds for each configuration to settle. It opens separate players
for the same 30-second moving fixture. Input 2 stays on Preview, so the
headless renderer omits its upload while its decoder continues running.

A successful diagnostic means the counters were consistent, each player
delivered frames, and the recording and receiver files had video packets.
It does not certify continuous delivery. Use the motion and acceptance
profiles for strict frame and marker checks. Compare stages on the same
runner. Loop boundaries, source decoding, and host scheduling all affect
short samples.

The [first staged run](https://github.com/ThiruvarankanM/mixora/actions/runs/51277008828)
used the application from 1a78e04. It predates the standalone clock probe.

| Stage | Rendered | Missed | Already missed at wake | Recording skips | Streaming skips |
|---|---:|---:|---:|---:|---:|
| Empty | 467 | 255 | 236 | — | — |
| One player | 495 | 226 | 201 | — | — |
| Four players | 463 | 262 | 214 | — | — |
| Four and recording | 467 | 253 | 243 | 1 | — |
| Four and both outputs | 456 | 269 | 257 | 6 | 2 |
| Five and both outputs | 490 | 232 | 220 | 1 | 0 |
| Six and both outputs | 485 | 239 | 205 | 48 | 54 |

Six was the highest player count tested. The empty run already exceeded
the zero-loss limit. Both encoders skipped more frames with six players
than with four or five in this sample.

## Frame clock and H.264 comparisons

The [timer control](https://github.com/ThiruvarankanM/mixora/actions/runs/51279388848)
missed 86 and 89 slots out of 480 with one long sleep. It missed none
with sleeps capped at 2 ms. Rechecking an absolute deadline limits how
much a late timer affects the next sleep. The macOS implementation keeps
the original 1 ms spin window. More frequent wakes can increase CPU use.

In the [staged run with shorter sleeps](https://github.com/ThiruvarankanM/mixora/actions/runs/51280649036)
the empty engine missed zero out of 721 slots. Four players with recording
and streaming missed eight out of 720, with 196 recording skips and 209
streaming skips. Six players missed zero out of 721, with 155 recording
skips and 143 streaming skips. The encoder counters matter even when the
Program clock delivers every slot.

Use `gh workflow run soak.yml -f profile=motion -f encoder=x264-live` to
compare the software preset with the default `auto` on hosted macOS.
Read the negotiated encoder from the output diagnostics. These runs
use different virtual hosts and do not establish a universal preference.

| Motion run | Program misses | Decoded MP4 | Decoded FLV | Paired markers (MP4 / FLV) |
|---|---:|---:|---:|---:|
| [Original sleeps, VideoToolbox](https://github.com/ThiruvarankanM/mixora/actions/runs/51273067617) | 1,697 | 3,752 | 3,744 | 81 / 81 |
| [Short sleeps, VideoToolbox](https://github.com/ThiruvarankanM/mixora/actions/runs/51280660757) | 26 | 3,445 | 3,515 | 82 / 81 |
| [Short sleeps, experimental x264](https://github.com/ThiruvarankanM/mixora/actions/runs/51282277604) | 10 | 5,063 | 5,357 | 80 / 80 |
| [Short sleeps, x264-live with I420](https://github.com/ThiruvarankanM/mixora/actions/runs/51283804088) | 20 | 4,703 | 4,893 | 77 / 77 |

All four motion runs failed the continuous delivery criteria. The last
run had 702 recording skips and 507 stream skips at the final sample.
Only 77 of 90 audio markers paired in each output. Neither the lower
Program miss count nor the ingress skew certifies synchronization.

## Physical Apple M5, 2026-12-23

Mac17,2 with an Apple M5 and 16 GB, macOS 27.3, on AC power. These are 90-second
motion runs with Apple's hardware encoder, MP4 recording and a loopback RTMP receiver.

| Build | Program misses | Encoder skips | Missing / repeated source frames | Slowest render | Result |
|---|---:|---:|---:|---:|---|
| 05f7fd5, one picture per file | 14 | 0 | 29 / 16 | 148 ms | failed |
| 0a51ba7, playback and readback queues | 1 | 0 | 1 / 0 | 42.6 ms | failed |
| c7d0570, prioritized render thread | 0 | 0 | 0 / 0 | 2.0 ms | passed 3 of 3 |

All 90 markers paired in both outputs of each c7d0570 run, with a worst drift of 18.7 ms.
With every core deliberately busy for a minute, raising the render thread's priority cut
the slowest render from 8.3 ms to 2.0 ms and the slowest media step from 13.6 ms to 2.3 ms.
A 90-second pass does not replace the four-hour acceptance run.

## Reading the delivery report

The hosted probe measures the MP4 and receiver FLV independently. A failure
in either output fails the run. For each decoded track, `gap_start_us` is the
timestamp immediately before its largest gap. Marker pairs are numbered from
one. At `worst_drift_pair`, `worst_audio_minus_video_us` is signed (negative
means audio arrived early) and `worst_drift_us` is the absolute change from
the first pair. These offsets measure the fixture's detected pulse edges.

For this one-pulse-per-second fixture, consecutive edges over 1.5 seconds
apart count as an internal gap. A gap on either track fails delivery even
if extra pulses during shutdown bring the total back up to the target.
