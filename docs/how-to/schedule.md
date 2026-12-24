# Go live and record on a schedule

Mixora can go live, record, recall a scene or run a macro by itself.

1. Open **Scenes → Set up…** and find **Schedule**.
2. Set the time, and choose **every day**, a weekday, or **once, on** a date.
3. Choose what happens and click **Add to schedule**. For **Record**, choose the
   folder. Each recording gets the date and time in its name.

Add one entry to start and another to stop. For several weekdays, add one entry for each.
Entries are listed under **Triggers**, where **Remove** deletes them. They are saved
with the show.

## Before a scheduled stream

Stream keys are not saved, so give them each time you open Mixora: type the
destinations under **Stream** and click **Use later**. If you have already been live since
opening Mixora, it uses those destinations again.

## Good to know

- Times follow the computer's clock. Mixora must be open with the show loaded, and the
  computer awake. An entry whose time passes while it is not is skipped, not run late.
- If something cannot start, Mixora shows why, and the rest of the schedule goes on.
- When the clocks change, a time that is skipped does not run and one that comes twice runs twice.

The [API](../api.md#triggers) can do any action on a schedule, using the event `minute_started`.
