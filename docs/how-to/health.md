# Find the cause of dropped frames

The bottom bar should say **Dropped 0**. If the number grows, open **Timing**
and compare:

| What you see | Likely cause | Try |
|---|---|---|
| Missed slots under **wake** | The computer is busy with something else | Close other programs |
| Missed slots under **media** | Preparing the pictures takes too long | Remove inputs or use smaller clips |
| Missed slots under **render** | Drawing takes too long | Use fewer overlays |
| **late** grows for one clip | That file decodes too slowly | Convert it to H.264 |
| A source's age keeps growing | A live source has stopped | Check its cable, then **Retry** |
| **skipped** grows, or a queue is full | The encoder cannot keep up | Stop recording or streaming |

At 60 fps there are 16.7 ms for each frame, so the **Render** time should stay well below that.

**Audio lead** shows how far sound is ahead of the picture entering the encoder.

For scripts, the API's [`get_diagnostics`](../api.md#timing-diagnostics) returns the same numbers.
