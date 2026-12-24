# Turn and zoom a camera

Mixora can steer cameras that turn by themselves (PTZ cameras) over the network. It speaks
VISCA, which most of them understand.

## Connect a camera

1. Add the camera's picture as an input.
2. Click **PTZ** on its tile and type the camera's IP address.
3. Choose the protocol. The camera's manual says which it knows:

   | Protocol | Cameras | Usual port |
   |---|---|---|
   | VISCA over IP (Sony) | Sony, and others that name it | UDP 52381 |
   | VISCA over UDP | many other brands | UDP 1259 |
   | VISCA over TCP | many other brands | TCP 5678 |

4. Click **Use this camera**. If your camera uses another port, add it to the address:
   `192.168.1.50:1260`.

## Steer it

- Hold the mouse on the black square and drag: right turns right, up looks up. Further
  from the middle is faster. Let go to stop.
- Hold **In** or **Out** to zoom, and **Near** or **Far** to focus by hand. **Auto** gives the
  focus back to the camera.
- **Home** looks straight ahead.

## Use presets

Aim the camera, set **Preset** to a number and click **Save**. The camera itself remembers the
place, zoom and focus. Click **Go**, or one of the buttons **1** to **8**, to go back there.

## Good to know

- The camera moves at once, also on air. Send it to a preset while it is not on Program.
- If a command does not arrive, or the camera refuses it, Mixora says so. Check the
  address and protocol, and that VISCA is turned on in the camera's own settings.
- How many presets there are depends on the camera.
- VISCA has no password. Keep cameras on a network that only your crew can use.
- Cameras on a serial cable or steered through NDI do not work yet.
- To recall a preset from a trigger, macro or script, use `ptz` in the
  [API](../api.md#actions).
