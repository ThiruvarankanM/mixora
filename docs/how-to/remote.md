# Use shortcuts and the browser remote

## Keyboard

| Key | What it does |
|---|---|
| Space | Cut |
| Enter | Auto transition |
| 1–9 | Put that input in Preview |
| Cmd/Ctrl + 1–9 | Put that input on Program |

To set your own keys, list them in a JSON file and start Mixora with
`mixora --shortcuts keys.json`:

```json
[{"key": "F1", "action": {"action": "set_overlay", "channel": 1, "input": 3}}]
```

Any [API action](../api.md#actions) works. A key can also switch to one of your
[window layouts](layout.md).

Pads and faders [work the same way](midi.md), and so do [OSC messages](osc.md).

## Control systems and scripts

The browser remote's address also takes [HTTP requests](../api.md#http) and
[WebSocket](../api.md) connections. Add `--listen-tcp 127.0.0.1:8089` for devices that
only speak [plain TCP](../api.md#tcp).

Controllers made for vMix, such as Companion, [also work](controllers.md).

## Browser remote

On the same computer, start Mixora with `mixora --listen 127.0.0.1:8088` and
open `http://127.0.0.1:8088/`.

For a phone or tablet on your network:

1. Set a password in the `MIXORA_PASSWORD` environment variable.
2. Start Mixora with `mixora --listen 0.0.0.0:8088`.
3. On the device, open `http://<computer address>:8088/`. Enter any user name
   and your password.

Click an input for Preview and double-click it for Program. Everyone
connected sees each change immediately. Under **Set up the show** you add inputs, record
and stream. Under **Instant replay** you [record cameras and play moments again](replay.md).

To give each person their own login and controls, see
[several operators](operators.md). To run Mixora without its window, see
[a computer without a screen](server.md).

The connection is not encrypted. Use it only on a network you trust.
