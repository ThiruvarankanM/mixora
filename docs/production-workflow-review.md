# Mixora production workflow review

Reviewed main at `ffbdda9` on 19 December 2026. The first three items affect an operator's ability to stay on air or deliver a recording. The [ordered acceptance checks](SCOREBOARD.md#production-acceptance-checks) translate these findings into test procedures. Track results in [features.yaml](../checklist/features.yaml).

## 1. Let an operator abandon a manual transition (SW-03, CT-05)

**Reproduced on the local macOS release server.** With two color inputs, set Program to 1 and Preview to 2. Send the following JSON frames in order to the [control API](api.md).

```json
{"method":"apply","action":{"action":"set_transition_position","kind":"fade","position":0.5}}
{"method":"apply","action":{"action":"set_transition_position","kind":"fade","position":0}}
{"method":"apply","action":{"action":"cut"}}
```

The second request returned an empty event list. Cut failed with “a transition is already running”. The [show reducer](../crates/mixora-core/src/show.rs) keeps the manual transition at zero. The [remote](../crates/mixora-control/web/remote.js) refreshes on events and resets the slider on completion. Another controller can lose track of intermediate movement.

**Acceptance check.** Return the bar to zero. Both controllers should see cancellation, original bus assignments and an idle switcher. Cut should immediately succeed. At 100%, swap exactly once. Exercise both directions with a second browser connected and reconnect at midpoint. Cancellation is a Mixora design recommendation. The reference establishes manual switching between Preview and Output. [vMix Fade Bar](https://news.vmix.com/help29/FadeBar.html)

## 2. Report which streams are still delivering (OU-03, MV-05, CT-05)

**Source and test evidence.** The [destination loss test](../crates/mixora-engine/tests/outputs.rs) explicitly retains two configured destinations after one fails. The [desktop](../crates/mixora-app/src/app.rs) and [API snapshot](../crates/mixora-control/src/protocol.rs) count that list. A newly connected operator misses the earlier loss event.

**Acceptance check.** With two local receivers, disconnect one and reconnect the remote. Show one failed destination by stable index and one remaining destination. Track connecting, transmitting and failed states separately. Preserve the existing configured count for clients. Keep stream keys out of diagnostics. Stop the last receiver and verify a single terminal event.

## 3. Verify recording delivery and frame timing (OU-01, MV-05)

**Source evidence.** The [engine](../crates/mixora-engine/src/lib.rs) finalizes asynchronously. It discards completed handles and ignores join results at shutdown. An operator can see recording stop before the file has finalized. The [encoder](../crates/mixora-media/src/encode.rs) can also shed queued frames independently of the render clock.

**Acceptance check.** Report finalizing, saved and failed states with a recording identifier. Simulate a finalization failure and confirm it reaches desktop and API clients even after another recording starts. Track source arrival, render misses, encoder loss and output timestamps independently. Decode the resulting file and compare video cadence and audio drift against a known timecode source. Include four 1080p60 inputs for four hours on reference hardware. [vMix Statistics](https://d3.vmix.com/help29/Statistics.html) · [OBS encoding performance](https://obsproject.com/kb/encoding-performance-troubleshooting/)

## 4. Prepare a complete shot before taking it live (SW-06, SW-07, SW-14, GR-05)

The [show model](../crates/mixora-core/src/show.rs) adds overlays directly to Program while Preview contains a single input. The [loader](../crates/mixora-engine/src/loader.rs) prepares media asynchronously. A successful add action alone cannot establish that the first frame is available.

- Stage the camera, lower third and inset in Preview. Verify Program pixels stay identical until the operator takes the shot. [Wirecast layered shots](https://www.telestream.net/pdfs/user-guides/Wirecast-14-Tutorial-Windows.pdf#page=14)
- Recall a named scene that changes two channels together and preserves a station logo on a third. Check show-file round trips and missing-source behavior. [mimoLive layer sets](https://mimolive.com/user-manual/using-mimolive/layer-sets-scenes/)
- Keep the outgoing graphic visible until the replacement has rendered its first frame. Test slow and failed loads. [CasparCG background preparation](https://casparcg.com/docs/wiki/protocols/amcp-protocol)

## 5. Automate predictable state changes (AT-01, AT-06, AT-07)

Start with a camera going on air triggering a delayed lower third. Define whether each trigger follows the primary shot, overlay visibility or playback. Cancel stale timers when the camera leaves Program. Test a rapid cut away and back, nested triggers, duplicate notifications and operator cancellation. The [API](api.md) delivers action results and broadcast events, so automation should consume one canonical event stream. [vMix Triggers](https://www.vmix.com/help29/Triggers.html) · [TriCaster Vectar macro triggers](https://www.vizrt.com/wp-content/uploads/2025/03/TriCaster_Vectar_8-4-250303.pdf#page=68)

## Evidence boundaries

The local REA skill at checkout `89455aecbc` guided the investigation. REA CLI 7.2.0 analyzed the HTML and JavaScript served by Mixora's release server. Parent evidence ID `ev_7809403570747e53f07bf3b59bc76e2774104ccf7dee2f9c2c54a5d2a7da8279`. Static analysis has partial coverage of dynamic callbacks. The T-bar result came from a separate live WebSocket replay. External product comparisons use public documentation under the [clean-room policy](legal/clean-room.md). This review covers selected workflows and makes no parity or sign-off claim.
