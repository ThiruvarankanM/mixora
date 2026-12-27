#!/bin/bash
# Linux only: checks single channels of a sound device on private PulseAudio and PipeWire servers.
set -euo pipefail
test=$(cargo test --locked -p mixora-media --features gstreamer --test channels --no-run --message-format=json |
  sed -n 's/.*"executable":"\([^"]*\)".*/\1/p' | tail -n 1)
dir=$(mktemp -d)
trap 'kill $(jobs -p) 2>/dev/null || true; kill $(cat "$dir/bus" 2>/dev/null) 2>/dev/null || true; wait; rm -rf "$dir"' EXIT
export XDG_RUNTIME_DIR=$dir XDG_STATE_HOME=$dir XDG_CONFIG_HOME=$dir PULSE_SERVER=unix:$dir/pulse/native

check() {
  for _ in $(seq 50); do pactl info >/dev/null 2>&1 && break; sleep 0.1; done
  pactl info | grep "Server Name"
  pactl load-module module-null-sink sink_name=eight channels=8 \
    channel_map=aux0,aux1,aux2,aux3,aux4,aux5,aux6,aux7 sink_properties=device.description=Eight
  sleep 1
  "$test" --ignored --nocapture
}

mkdir -m 700 "$dir/pulse"
pulseaudio -n --daemonize=no --exit-idle-time=-1 --use-pid-file=no \
  -L "module-native-protocol-unix socket=$dir/pulse/native auth-anonymous=1" &
check
kill %1
wait %1 || true
rm -f "$dir/pulse/native"

DBUS_SESSION_BUS_ADDRESS=$(dbus-daemon --session --fork --print-address=1 --print-pid=9 9>"$dir/bus")
export DBUS_SESSION_BUS_ADDRESS
pipewire &
sleep 1
wireplumber &
pipewire-pulse &
check
echo "single channels work on both sound servers"
