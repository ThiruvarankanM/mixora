#!/bin/sh
# Runs the MIDI tests in a virtual machine, as the kernels of hosted Linux runners have no sound.
set -eu
tests=$(cargo test --locked -p mixora-control --test midi --test midi_start --no-run --message-format=json |
  jq -r 'select(.executable != null and .profile.test) | .executable')
kernel=$(ls /boot/vmlinuz-*-generic | tail -n 1)
# The machine sees these files, but has a /tmp of its own.
work=$PWD/target/midi
mkdir -p "$work"
{
  echo "set -ex"
  echo "modprobe snd-seq"
  echo "export HOME=/tmp CI=1"
  for test in $tests; do echo "$test"; done
  echo "echo every MIDI test passed"
} > "$work/run.sh"
sudo vng --run "$kernel" --cpus 4 --memory 6G --exec "bash $work/run.sh" 2>&1 | tee "$work/log"
grep -q "^every MIDI test passed" "$work/log"
