# Put several inputs in one picture

An input can hold other inputs on top of its own picture, such as two guests over
a background, or a clip in the corner of a camera. It then behaves like one input:
cut to it, fade it, or use it as an overlay.

## Build a layout

1. Add the background as an input, then the cameras and clips that go on it.
2. Click **Edit** on the background.
3. Click **+ Layer** and choose an input. It starts small, in the top right corner.
4. Open the layer to change its position, zoom, rotation and crop.
   **Move up** draws it above the next layer.
5. Click **Apply**.

An input can hold any number of others, and those can hold others too. Only a loop, an
input inside itself, is refused. Each input that holds others takes some graphics memory
and time, so watch **Missed slots** under **render** in [Health](health.md).

## Good to know

- Colour and key settings of each input still apply. To put someone in front of a
  background, key the camera and add it as a layer on the background.
- A layer's position is separate from the input's own, so one camera can be
  full screen in one place and small in another.
- An input that is **heard only while on Program** is also heard while it is a
  layer of something on Program.
- Scenes remember layers. Removing an input also takes it out of every layout.
