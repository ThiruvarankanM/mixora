# Mixora scoreboard

Generated from `checklist/features.yaml` by `cargo xtask scoreboard`. Do not edit by hand.

| | Done | In progress | Total | Progress |
|---|---:|---:|---:|---:|
| Parity | 0 | 22 | 83 | 0% |
| Beyond parity | 0 | 6 | 43 | 0% |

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
| P1 | Core switcher | 0/20 | 0/6 | 0% |
| P2 | Pro production | 0/40 | 0/11 | 0% |
| P3 | Broadcast | 0/21 | 0/13 | 0% |
| P4 | Beat vMix | 0/2 | 0/13 | 0% |
| P5 | Hardening | 0/0 | 0/0 | - |

## By category

| Category | Parity | Extras | Progress |
|---|---:|---:|---:|
| Inputs (IN) | 0/17 | 0/3 | 0% |
| Switching and Mixing (SW) | 0/12 | 0/2 | 0% |
| Transitions (TR) | 0/4 | 0/1 | 0% |
| Titles and Graphics (GR) | 0/6 | 0/2 | 0% |
| Audio (AU) | 0/9 | 0/3 | 0% |
| Outputs, Recording and Streaming (OU) | 0/11 | 0/2 | 0% |
| Remote Guests (RG) | 0/3 | 0/2 | 0% |
| Instant Replay (RP) | 0/5 | 0/2 | 0% |
| Multiview and Monitoring (MV) | 0/3 | 0/2 | 0% |
| Control and Integration (CT) | 0/7 | 0/5 | 0% |
| Automation (AT) | 0/4 | 0/8 | 0% |
| Project, Files and Customization (PR) | 0/1 | 0/6 | 0% |
| Platform and Deployment (PL) | 0/1 | 0/5 | 0% |

## In progress

- **IN-01** USB / webcam capture (UVC) on all OSes (P1)
- **IN-03** Video files (MP4, MOV, MKV, ProRes, DNxHD, HEVC, AV1) with loop/play/pause/seek (P1)
- **IN-04** Image files (PNG, JPG, GIF, WebP) and image sequences (P1)
- **IN-05** Audio files and audio-only devices (P1)
- **IN-06** Web browser input (HTML page, with transparency) (P1)
- **IN-11** Colour / blank / test pattern inputs (P1)
- **IN-20** Input count limited only by hardware (no tier caps) (P1)
- **SW-01** Preview and Program monitors (P1)
- **SW-02** Cut and Auto transition buttons (P1)
- **SW-03** T-bar for manual transitions (P1)
- **SW-07** Overlay channels (8+) (P2)
- **SW-08** Input position, crop, zoom, rotate, pan (P1)
- **SW-12** Resolutions up to 4K (and beyond if hardware allows), all frame rates incl. 50/59.94/60 (P2)
- **TR-01** Cut, Fade, Merge, Wipe, Slide, Zoom, Fly and similar effects (P1)
- **TR-03** Adjustable duration per transition (P1)
- **AU-01** Audio mixer with per-input faders, mute, solo, meters (P1)
- **OU-01** Recording to file (MP4, MOV, MKV, ProRes) with hardware encoders (P1)
- **OU-03** Streaming RTMP/RTMPS to multiple destinations simultaneously (P1)
- **OU-09** Fullscreen output to secondary monitor (P1)
- **MV-05** Health panel: dropped frames, render time, encoder load (P1)
- **CT-01** Keyboard shortcuts for every action (P1)
- **CT-02** Web controller (browser remote) (P1)
- **CT-05** WebSocket real-time API with event subscriptions (P1)
- **PR-01** Save / load presets (show files) (P1)
- **PR-02** Plain-text show files (JSON/YAML), Git-friendly (P1)
- **PL-01** Windows 10/11 installer (signed) (P1)
- **PL-02** macOS (Apple Silicon + Intel) signed and notarized (P1)
- **PL-03** Linux (AppImage / Flatpak / .deb) (P1)
