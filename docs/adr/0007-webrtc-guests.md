# ADR 0007: Guests join over WebRTC with str0m

- Status: accepted
- Date: 2026-12-24

## Context

Guests join from a browser without installing anything, so their picture and sound
arrive over WebRTC. The page needs HTTPS, or browsers refuse to open the camera.

Options considered:

- GStreamer's `webrtcbin`: needs the libnice plugin, which Homebrew's GStreamer
  leaves out, and gives little control over reconnecting.
- A hosted service: easy to reach, but costs money and sends every guest through
  someone else's computers.
- `str0m`: a Rust WebRTC library that does no I/O of its own.

## Decision

`str0m` carries the transport on one thread and one UDP port for all guests.
GStreamer decodes. Browsers join with WHIP (RFC 9725) on a small HTTPS server that
serves the join page and nothing else. Each guest input has a secret key, and the key
in the link is the only way in. Mixora makes a certificate, or uses the operator's.

Guests get Program back as one VP8 picture, scaled on the GPU and compressed once for
all of them. Each guest has a mix and an Opus encoder of their own, because each mix
leaves out a different voice.

## Consequences

- One port to open in a firewall, and the same code on every system.
- Browsers warn about the certificate unless the operator brings one.
- All guests get the same picture quality, whatever their connection.
- There is no relay, so guests whose network blocks UDP cannot join.
