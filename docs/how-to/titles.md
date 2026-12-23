# Put names and text on screen

## Add a title

1. Click **+ Add input → Title**. It starts as a name and a role on a dark bar.
2. Click **Edit** on its tile and type the real name and role.
3. Click **Apply**.
4. Under **Overlays**, choose the title on a free channel to show it over Program.
   Choose **Off** to take it away.

You can change a title while it is on air. The old text stays until the new text is ready.

## Change the design

In the same **Edit** window:

- **+ Text** and **+ Box** add more. Later items are in front.
- **X** and **Y** are fractions of the screen: 0 is the left or top edge, 0.5 the middle.
- **Left**, **Center** and **Right** choose which part of the text sits at X.
- Click a colour swatch to change the colour or how see-through it is.

Titles are saved in the show file. To change text from another program, such as a script
that knows the score, use the API's [`set_title`](../api.md#titles).

To show a title automatically when someone goes on air, see [scenes](scenes.md).
