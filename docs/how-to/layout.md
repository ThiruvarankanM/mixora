# Arrange the window

Every operator can have their own window: the sound operator with the audio
buses open, the director with a large Program picture.

## Move and hide panels

1. Open **Layout** and tick **Move panels**. Each panel gets a title.
2. Drag a title to move that panel. Drop it on another panel to stack the two;
   the titles then work as tabs.
3. Drag the line between two panels to change their sizes.
4. Untick **Move panels**, so that nothing moves during the show.

To hide or show a panel, use **Layout → Panels**. The audio buses and the
[scopes](scopes.md) are hidden at first.
Cut and the other transition buttons always stay at the bottom of the window.

For a light or dark window, use **Layout → Theme**.

## Save it under your name

Type your name in the **Layout** menu and press **Save layout**. Pick a name in the
same menu to switch to that layout, or **Built-in** to go back to the first one.
Later changes are kept only when you save again.

Mixora opens with the layout picked last. To choose one when starting:

```sh
mixora --layout Sound
```

To switch with a key, add it to your [shortcuts file](remote.md#keyboard):

```json
[{"key": "F5", "layout": "Sound"}]
```

Layouts belong to the computer, not to the show, so opening a show never changes your
window. They are kept in `layouts.json`:

| System | Folder |
|---|---|
| macOS | `~/Library/Application Support/Mixora` |
| Windows | `%APPDATA%\Mixora` |
| Linux | `~/.config/Mixora` |

Copy that file to use the same layouts on another computer.
