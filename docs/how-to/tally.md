# Show who is on air with tally lights

A tally light tells people in front of a camera, and behind it, when that camera is live.

- **Red**: on air. This includes overlays, inputs inside other inputs, and both sides of a
  running transition.
- **Green**: in Preview, so probably next.

## Use a phone as a light

1. [Open the browser remote](remote.md#browser-remote) for phones on your network.
2. On the phone, open the same address with `/tally` at the end, such as
   `http://192.168.1.10:8088/tally`.
3. Choose the input. The address now ends with it, so a bookmark comes back to the same light.

Stripes and "No connection" mean the phone cannot reach Mixora, so do not trust it as "off".
Turn off the phone's automatic screen lock. Whoever has the password can also use the remote.

## Send tally to lights and displays

Many tally boxes, under-monitor displays, multiviewers and camera controllers understand the
TSL UMD protocol. Start Mixora with the address of each one:

```sh
mixora --tally-to 192.168.1.50:8900 --tally-to 192.168.1.51:8900
```

The device's settings say which UDP port it listens on. Input 1 is display address 1, input 2
is address 2, and so on. Each message also carries the input's name.

| | Version 3.1, the default | Version 5, with `--tally-version 5` |
|---|---|---|
| Inputs | The first 126 | All |
| Preview | Lamp 1 | All lamps green |
| On air | Lamp 2 | All lamps red |
| Name | 16 plain letters | 64 of any kind |

If red and green are swapped with version 3.1, swap the two lamps in the device's settings.

Mixora repeats the state every second, so a light that was just turned on catches up. When
Mixora closes, it turns the lights off. The protocol has no password and is not encrypted, so
use it on a network you trust.

## Build your own

The [API](../api.md) sends a `tally_changed` event with the inputs on air and up next. Any
[trigger](../api.md#triggers) can use it too.

The protocol is described in the
[TSL UMD protocol document](https://tslproducts.com/wp-content/uploads/TSL-UMD-protocol.pdf).
