# Save scenes and automate titles

A **scene** is a saved shot: what is in Preview and Program, the overlays, and
the position, colour and key of those inputs.

## Save a scene

1. Set up the shot.
2. Open **Scenes → Set up…**.
3. To leave some overlays as they are on recall, such as a station logo on
   channel 8, select them under **Leave overlays alone**.
4. Type a name and click **Save this shot**.

Saving again with the same name replaces the scene.

## Recall a scene

Choose it from the **Scenes** menu or tap it in the browser remote. Everything
changes on the same frame. If one of its inputs was removed, Mixora says which one and
leaves the live shot alone.

## Show a title when someone goes on air

1. Open **Scenes → Set up…**.
2. Under **Triggers**, choose the shot, how long to wait, the title and its
   overlay channel.
3. Click **Add**.

The title comes off when the shot leaves Program. If the shot leaves before the
wait is over, the title is not shown.

**Scenes → Cancel waiting triggers** stops anything about to happen.
**Run trigger** starts one by hand, including its wait.

## Record a macro

1. Open **Scenes → Set up…**, type a name under **Triggers** and click
   **Record macro**.
2. Do the steps once: cuts, overlays, audio, anything.
3. Click **Stop recording** in the same window.

Play it back from **Scenes → Run trigger** or its button in the browser remote.
The steps run with the timing you used. What triggers do while you record is
left out, because they run again during playback. Stream keys are left out too:
a recorded **Go live** streams to the last destinations you used.

## Go further

Any event can run any action. Set up other triggers with the [WebSocket API](../api.md#triggers).

Scenes and triggers are saved with the show.
