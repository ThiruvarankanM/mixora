# Measure the picture with scopes

Eyes get used to a wrong picture, and screens differ. Scopes show what is really there.

Open **Layout → Panels** and tick **Scopes**. Choose **Program** or **Preview** above them.

| Scope | What it shows | Look for |
|---|---|---|
| Waveform | Brightness from black (bottom) to white (top), for each place from left to right | A trace flattened at the top has lost its highlights; at the bottom, its shadows |
| Vectorscope | Colour: grey in the middle, stronger colours further out | A white wall that is off the middle has a colour cast |
| Histogram | How much of the picture has each amount of red, green and blue | Everything on the left is too dark, everything on the right too bright |

The boxes in the vectorscope are where the colours of the **Color bars** input land.

## Match two cameras

1. Point both cameras at the same white paper.
2. Put the first one on Program and the second one in Preview.
3. Switch the scopes between the two. Change the second camera's [colours](colour-and-keying.md)
   until its trace is as high as the first one's and its dot is in the middle of the vectorscope.

Hidden scopes cost nothing. Other programs can read the numbers of Program with
[`get_scopes`](../api.md#scopes).
