# Save scenes and automate titles

A **scene** is a saved shot: what is in Preview and Program, the overlays, and
the position, colour, key and layers of those inputs.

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

## Build an automation from blocks

1. Open **Scenes → Set up…** and click **New automation…**.
2. Type a name.
3. After **When**, choose what starts it, such as **an input goes on air** or
   **a countdown ends**. **I run it** waits for you to run it by hand.
4. Click a block to add it at the end, or drag it to its place in the list.
   Set its input, time or name in the list.
5. Drag **☰** to move a block. **Wait** holds back everything below it.
6. Click **Save**.

To change an automation or a recorded macro later, click **Edit** next to it.
Steps that have no block of their own, such as a colour change in a macro, are
shown by name; you can move and remove them.

## Record a macro

1. Open **Scenes → Set up…**, type a name under **Triggers** and click
   **Record macro**.
2. Do the steps once: cuts, overlays, audio, anything.
3. Click **Stop recording** in the same window.

Play it back from **Scenes → Run trigger** or its button in the browser remote.
The steps run with the timing you used. What triggers do while you record is
left out, because they run again during playback. Stream keys are left out too:
a recorded **Go live** streams to the last destinations you used.

## Run it only if…

A **variable** is a value with a name, like a number on a scoreboard. Triggers
and macros can look at it, and at what is on air, before they run.

1. In **Scenes → Set up…**, type a name and a value under **Variables** and
   click **Set**. Count a number up or down with **+** and **−**.
2. Click **Only if…** next to a trigger or macro.
3. Choose what to look at, how to compare it and the value. Click **Add
   condition**.

With several conditions, all must be true. They are checked when the wait is
over. If one is not true, nothing happens.

For "if this, else that", make two macros with opposite conditions, such as
**is** and **is not**. A macro can change variables too: change them while you
record it.

Variables and their values are saved with the show.

## Go further

Any event can run any action. Set up other triggers with the [API](../api.md#triggers).
For example, this covers Program with a slate (input 2) when camera 1 fails, and
a second trigger on `input_recovered` with `"input": null` takes it off again:

```json
{ "method": "apply", "action": { "action": "set_trigger", "trigger": {
  "name": "Slate on",
  "when": { "event": "input_failed", "input": 1 },
  "actions": [{ "action": "set_overlay", "channel": 1, "input": 2 }]
} } }
```

## Act on time

This cuts to Preview when the countdown on input 3 reaches zero:

```json
{ "method": "apply", "action": { "action": "set_trigger", "trigger": {
  "name": "Go",
  "when": { "event": "timer_ended", "input": 3 },
  "actions": [{ "action": "cut" }]
} } }
```

To go live, record or run a macro at a set time, see [the schedule](schedule.md).
With the API any action can: this starts that countdown every day at 19:25.

```json
{ "method": "apply", "action": { "action": "set_trigger", "trigger": {
  "name": "Doors open",
  "when": { "event": "minute_started", "time": "19:25" },
  "actions": [{ "action": "start_timer", "input": 3 }]
} } }
```

Scenes and triggers are saved with the show.
