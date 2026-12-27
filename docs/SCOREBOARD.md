# Mixora scoreboard

Generated from `checklist/features.yaml` by `cargo xtask scoreboard`. Do not edit by hand.

| | Done | In progress | Total | Progress |
|---|---:|---:|---:|---:|
| Parity | 58 | 13 | 83 | 70% |
| Beyond parity | 36 | 5 | 43 | 84% |

## Production acceptance checks

Follow these in order. A checked box means a passing run has recorded evidence. Feature totals follow the [definition of done](../CONTRIBUTING.md#definition-of-done-for-a-checklist-item). See the [workflow review](production-workflow-review.md) for findings and references.

### P1 · Core switcher

- [x] **T-BAR · Recover from an abandoned transition** (SW-03, CT-05, CT-02)
  With two controllers, move from zero to halfway, reconnect one client and return to zero. Both clients must show idle with the original bus assignments and one cancellation event. Cut must work immediately. Repeat to 100% and verify exactly one swap. Reject manual takeover during Auto.
  Evidence — Apple M5, release e9f098a, two WebSocket controllers. [Live regression](../scripts/check-live.mjs) passed 2026-12-19.
- [ ] **STREAM-LOSS · Identify surviving stream destinations** (OU-03, CT-05, MV-05)
  Stream to two receivers over RTMP and RTMPS. Disconnect one and reconnect a controller. Desktop and API must distinguish connecting, transmitting and failed destinations by stable index. Verify the surviving receiver still gets frames, the configured count stays two and no key appears in events, snapshots or logs. Disconnect the last receiver and expect exactly one stop event.
- [ ] **FILE-CLOSE · Confirm each recording reaches disk** (OU-01, CT-05)
  Record H.264 in MP4, MOV and MKV and ProRes in MOV. Identify the encoder used. Stop recording A and start B while A finalizes. Force a final write error for A. Desktop and API must associate finalizing and exactly one saved or failed result with each ID. Verify B decodes through its last frame with audio after shutdown.
- [ ] **FRAME-LOSS · Locate missing frames and audio drift** (MV-05, OU-01, OU-03)
  Feed numbered frames with synchronized audio markers. Independently stall a source, delay rendering and saturate an encoder. Compare source arrivals, render misses, encoder drops and receiver timestamps with the injected faults. Check decoded output for monotonic timestamps and report initial and final audio offsets, worst drift and missing frame numbers.
- [ ] **AUDIO · Keep the master mix alive** (AU-01, IN-05)
  Mix a microphone and looping tone alongside four silent video inputs. Verify fader and meter response, mute, solo and removal of the soloed input. Decode a recording and confirm the tone returns after solo removal. Disconnect the microphone and check that the file audio continues and the operator sees the fault.
- [ ] **MEDIA · Prove source readiness and recovery** (IN-03, IN-04, IN-06, IN-11)
  Exercise every listed format with known fixtures, including animated GIFs, numbered frames and a transparent web page. Verify first-frame pixels, timing, pause, seek, loop and restart where applicable. Try missing and corrupt files and an unreachable URL. Show the affected input and keep color bars on Program.
- [ ] **SWITCH · Verify the audience sees the intended shot** (SW-01, SW-02, SW-08, TR-01, TR-03, OU-09)
  Cue a cropped, rotated and scaled input. Check that Preview changes independently of Program. Exercise Cut and every listed effect at two durations. Compare first, middle and final pixels and frame counts at 59.94 and 60 fps. Confirm the second display follows Program and Escape closes only that display.
- [ ] **CONTROL · Keep operators in sync** (CT-01, CT-02, CT-05)
  Round-trip every action through shortcut configuration and the API. Compare the desktop and two browser clients after remote actions, reconnection and show replacement. Exercise a slow client and confirm the other can still cut. Reject unauthorized LAN requests and cross-origin browser connections.
- [ ] **SHOW-FILE · Reopen existing productions safely** (PR-01, PR-02)
  Load an older show without overlay fields. Save and reload with edits and verify stable input IDs, transforms, audio settings and bus assignments. Compare two consecutive saves for stable text. Reject broken references without replacing the active show. Check that stream keys and running outputs stay out of the file.
- [ ] **INSTALL-WIN · Verify Windows installation** (PL-01)
  On clean Windows 10 and 11 hosts, verify the installer signature, install, launch, play a clip with audio, record a playable MP4 and uninstall.
- [ ] **INSTALL-MAC · Verify macOS distribution** (PL-02)
  Check signing and notarization on Intel and Apple Silicon. Install from the DMG, grant device permissions, preview a camera and record a playable clip with the bundled media runtime on a clean machine.
- [ ] **INSTALL-LINUX · Verify Linux distribution** (PL-03)
  Install each advertised package on a clean supported distribution. Verify media dependencies resolve, play an animated GIF and a video with sound, record a playable clip and remove the package.
- [ ] **FIRST-SHOW · Time a new operator's first broadcast** (IN-01, SW-01, OU-03)
  Give a new operator two connected UVC cameras and a test receiver URL. Time from first launch to the receiver showing both cameras in sequence with audio. Pass in under five minutes. Record OS, devices, elapsed time and any assistance.
- [ ] **FOUR-HOUR · Run the alpha endurance test** (IN-20, MV-05, OU-01, OU-03)
  On documented reference hardware mix four independent 1080p60 feeds for four hours with repeated switches. Require zero dropped Program frames. Record and stream during the run and verify delivery using FRAME-LOSS. Archive counters, hardware, build and output measurements. Separately add inputs beyond four and document the first resource bottleneck or highest tested count.

### P2 · Pro production

- [ ] **STAGE · Prepare a layered shot off air** (SW-06, SW-07, SW-12)
  Stage a camera, lower third and inset on Preview over a fixed Program test pattern. Compare Program pixels before Take. Check one coordinated change on Take, eight independently switchable overlays, layer order and persistent graphics across cuts. Repeat at 1080p and 4K on capable hardware.
- [ ] **RECALL · Recall only the intended layers** (SW-14, SW-07)
  Save and reopen a scene that changes two overlays while preserving a station logo on a third. Verify both changes appear on the same frame. Remove a required source and verify recall reports the missing source and preserves the live shot.
- [ ] **GRAPHICS · Replace a graphic only when ready** (GR-05, SW-07)
  Delay the first rendered frame of a replacement graphic and then fail a load. The outgoing graphic must remain visible in both cases. Retry successfully, confirm transparency and verify the replacement appears without a blank frame.
- [ ] **TRIGGERS · Keep delayed actions tied to the correct shot** (AT-01, AT-06, AT-07)
  Record a macro that shows a delayed lower third on camera entry. Test primary, overlay and playback events separately. Cut away and back before the timer expires. Only the latest entry may fire. Check duplicate notifications, a recursive trigger and manual cancellation. Verify one execution per intended event and continued manual switching.

## By phase

| Phase | Goal | Parity | Extras | Progress |
|---|---|---:|---:|---:|
| P1 | Core switcher | 13/20 | 4/6 | 65% |
| P2 | Pro production | 28/40 | 9/11 | 73% |
| P3 | Broadcast | 16/21 | 11/13 | 79% |
| P4 | Beat vMix | 1/2 | 12/13 | 87% |
| P5 | Hardening | 0/0 | 0/0 | - |

## By category

| Category | Parity | Extras | Progress |
|---|---:|---:|---:|
| Inputs (IN) | 10/17 | 2/3 | 60% |
| Switching and Mixing (SW) | 11/12 | 2/2 | 93% |
| Transitions (TR) | 4/4 | 1/1 | 100% |
| Titles and Graphics (GR) | 6/6 | 2/2 | 100% |
| Audio (AU) | 7/9 | 2/3 | 75% |
| Outputs, Recording and Streaming (OU) | 3/11 | 2/2 | 38% |
| Remote Guests (RG) | 2/3 | 2/2 | 80% |
| Instant Replay (RP) | 5/5 | 2/2 | 100% |
| Multiview and Monitoring (MV) | 2/3 | 2/2 | 80% |
| Control and Integration (CT) | 3/7 | 4/5 | 58% |
| Automation (AT) | 4/4 | 8/8 | 100% |
| Project, Files and Customization (PR) | 1/1 | 6/6 | 100% |
| Platform and Deployment (PL) | 0/1 | 1/5 | 17% |

## In progress

- **IN-01** USB / webcam capture (UVC) on all OSes (P1)
- **IN-05** Audio files and audio-only devices (P1)
- **IN-19** Phone as wireless camera (WebRTC/WHIP from mobile browser) (P2)
- **SW-12** Resolutions up to 4K (and beyond if hardware allows), all frame rates incl. 50/59.94/60 (P2)
- **OU-01** Recording to file (MP4, MOV, MKV, ProRes) with hardware encoders (P1)
- **OU-03** Streaming RTMP/RTMPS to multiple destinations simultaneously (P1)
- **OU-09** Fullscreen output to secondary monitor (P1)
- **OU-12** Multiple independent outputs with different sources (P2)
- **RG-01** Browser-based guest join via link (no install) (P2)
- **MV-02** Multiview as an output (NDI/OMT/fullscreen) (P2)
- **CT-02** Web controller (browser remote) (P1)
- **CT-04** vMix-compatible API layer (Companion / Stream Deck work unchanged) (P2)
- **CT-06** MIDI controllers (P2)
- **CT-10** PTZ camera control (VISCA, VISCA-over-IP, NDI PTZ) with presets (P3)
- **PL-01** Windows 10/11 installer (signed) (P1)
- **PL-02** macOS (Apple Silicon + Intel) signed and notarized (P1)
- **PL-03** Linux (AppImage / Flatpak / .deb) (P1)
- **PL-05** Docker image for cloud GPU servers (P4)
