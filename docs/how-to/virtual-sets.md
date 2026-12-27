# Put people in a virtual set

A **virtual set** is a room drawn in 3D: walls, a floor and, if you like, a desk. You stand
in front of a green screen, and the picture shows you in the room. When the camera moves,
near things move more than far ones, as in a real studio.

## Set it up

1. Add the camera, click **Edit** on it and [key out the green](colour-and-keying.md).
2. Click **+ Add input**, **Virtual set** and choose a room: **News**, **Daylight** or **Stage**.
3. Click **Edit** on the set, then **+ Layer**, and choose the camera.
4. Open the layer to place the person. **Desk** puts a desk in front of them,
   and the colour beside it is for the lights and trim.
5. Click **Apply**.

To hang a clip or slides on the wall, add them as a layer too, click **On the wall** and make
them smaller. Layers further down the list are behind the ones above.

## Move the camera

Click **Shots** on the set's tile. Every set starts with four: **Wide**, **Close**, **Left**
and **Right**. **Move for** sets how long the camera takes to get there; with 0 ms it cuts.
Save shots of your own as with [any other input](shots.md).

To cut or fade between two angles, click **As input** next to a shot. This adds a second
set with the same people in it. Later changes to one do not change the other.

## Build a set from your own pictures

1. Add a virtual set and choose **Own pictures**. This is an empty room.
2. Add your background as its first layer and set **Distance** to 2 or more.
3. Add the people, at distance 1.
4. Add what is in front of them, such as a desk with a transparent background,
   and set its **Distance** to 0.8.

Use pictures larger than the show, such as 4K in a 1080p show, so they stay sharp in close shots.

## Good to know

- **Distance** is counted in steps from the camera of the wide shot: people are at 1,
  the wall is at 2, and the desk is at 0.8. Layers closer than 0.8 are in front of the desk.
  In other inputs it does nothing.
- A layer is a flat picture that faces the camera, so stay with small moves to the side.
- The camera goes past things that are close. The desk is gone from a zoom of 5.
- The room is not lit by your lights. [Correct the camera's colours](colour-and-keying.md)
  until the person fits in.
- From a script, macro or the [API](../api.md#actions), use `recall_shot` for the camera
  and `set_source` for the room.
