#!/usr/bin/env bash
# Runs a command on a headless Wayland desktop whose screen is red and shared without asking.
set -euo pipefail

if [ -z "${INSIDE:-}" ]; then
  INSIDE=1 exec dbus-run-session -- "$0" "$@"
fi

XDG_RUNTIME_DIR=$(mktemp -d)
export XDG_RUNTIME_DIR XDG_CONFIG_HOME=$XDG_RUNTIME_DIR/config
export XDG_CURRENT_DESKTOP=sway XDG_SESSION_TYPE=wayland
export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
unset DISPLAY WAYLAND_DISPLAY

mkdir -p "$XDG_CONFIG_HOME"/{sway,xdg-desktop-portal,xdg-desktop-portal-wlr}
echo 'output * resolution 640x360 bg #ff0000 solid_color' > "$XDG_CONFIG_HOME/sway/config"
printf '[preferred]\ndefault=wlr\n' > "$XDG_CONFIG_HOME/xdg-desktop-portal/portals.conf"
printf '[screencast]\noutput_name=HEADLESS-1\nchooser_type=none\n' \
  > "$XDG_CONFIG_HOME/xdg-desktop-portal-wlr/config"

trap 'kill $(jobs -p) 2>/dev/null || true' EXIT
pipewire &
wireplumber &
sway &
for _ in $(seq 100); do
  socket=$(find "$XDG_RUNTIME_DIR" -maxdepth 1 -name 'wayland-*' ! -name '*.lock' -printf '%f\n')
  [ -n "$socket" ] && break
  sleep 0.1
done
export WAYLAND_DISPLAY=${socket:?sway did not start}
dbus-update-activation-environment --all
if [ -n "${PRE:-}" ]; then
  /usr/libexec/xdg-desktop-portal-wlr -l DEBUG &
  sleep 1
fi

"$@"
