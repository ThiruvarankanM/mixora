#!/bin/bash
# Runs a command on a Linux desktop with two made-up displays. Needs root,
# xserver-xorg-core, xserver-xorg-video-dummy, x11-xserver-utils and openbox.
set -euo pipefail
dir=$(mktemp -d)
cat > "$dir/xorg.conf" <<'CONF'
Section "Device"
  Identifier "card"
  Driver "dummy"
  VideoRam 65536
EndSection
Section "Screen"
  Identifier "screen"
  Device "card"
  DefaultDepth 24
  SubSection "Display"
    Depth 24
    Virtual 2304 720
  EndSubSection
EndSection
CONF
export DISPLAY=:97
Xorg $DISPLAY -config "$dir/xorg.conf" -logfile "$dir/log" -noreset -nolisten tcp 2> "$dir/errors" &
server=$!
trap 'kill $server; wait $server || true; rm -r "$dir"' EXIT
for _ in $(seq 100); do xrandr > "$dir/displays" 2>&1 && break; sleep 0.1; done
xrandr --newmode small 60 1280 1300 1320 1400 720 723 728 740
xrandr --newmode smaller 40 1024 1040 1060 1100 576 579 584 600
xrandr --addmode DUMMY0 small
xrandr --addmode DUMMY1 smaller
xrandr --output DUMMY0 --primary --mode small --pos 0x0 --output DUMMY1 --mode smaller --pos 1280x0
openbox &
manager=$!
"$@"
kill $manager
