# Control Mixora with OSC

Touch surfaces such as TouchOSC, show control software such as QLab, and many lighting
desks can send OSC messages. Mixora does what the address of a message says.

## Connect

On the same computer, start Mixora with `mixora --listen-osc 127.0.0.1:8000`, then send
to port 8000 of `127.0.0.1` over UDP.

For a tablet or another computer, name each one that may send:

```sh
mixora --listen-osc 0.0.0.0:8000 --osc-from 192.168.1.20 --osc-from 192.168.1.21
```

OSC has no password and is not encrypted. Mixora ignores every device you did not name,
but use it only on a network you trust.

## Addresses

An address is `/mixora/`, the name of any [API action](../api.md#actions), then the name
and value of each of its fields:

| Address | Value | What it does |
|---|---|---|
| `/mixora/cut` | | Cuts |
| `/mixora/set_program/input/2` | | Puts input 2 on Program |
| `/mixora/transition/kind/fade/duration_ms/500` | | Fades in half a second |
| `/mixora/set_overlay/channel/1/input/3` | | Shows input 3 on overlay 1 |
| `/mixora/set_overlay/channel/1/input/null` | | Takes overlay 1 off |
| `/mixora/set_program/input` | `2` | Puts the input in the value on Program |
| `/mixora/recall_scene/name` | `Opening titles` | Recalls a scene |
| `/mixora/fader/input/1` | 0 to 1 | Moves the fader of input 1 |
| `/mixora/fader/bus/master` | 0 to 1 | Moves the master fader |
| `/mixora/fader/t_bar/fade` | 0 to 1 | Moves the T-bar, in both directions |
| `/mixora/apply` | JSON text | Does any action, written as in the API |

Buttons act when pressed: a value of 0 on a complete address does nothing. The top of a
sound fader is 0 dB.

## Light up buttons

Send `/mixora/subscribe` to hear what is on air. If your device listens on another port
than it sends from, add that port: `/mixora/subscribe/9000`.

Mixora then sends 1 or 0 to the address of each button, such as
`/mixora/set_program/input/2`, `/mixora/set_preview/input/2` and
`/mixora/set_overlay/channel/1/input/2`. It also sends `/mixora/recording` and
`/mixora/streaming`. Subscribe again after restarting Mixora.

A message Mixora cannot follow is answered with `/mixora/error` and the reason.

## Without a window

`mixora-server --listen-osc 127.0.0.1:8000` works the same way.
