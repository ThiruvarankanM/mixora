#!/bin/sh
# Records in a container, saves the show and stops it: scripts/check-docker.sh <image>
set -eu
folder=$(mktemp -d)
name=mixora-check-$$
trap 'docker logs "$name" || true; docker rm -f "$name" > /dev/null; rm -rf "$folder"' EXIT
cp crates/mixora-engine/tests/fixtures/tone.wav "$folder"

if docker run --rm "$1"; then
  echo "The server must not be open to the network without a password" >&2
  exit 1
fi

docker run -d --name "$name" --user "$(id -u):$(id -g)" -v "$folder:/show" \
  -p 127.0.0.1:29645:8088 -e MIXORA_PASSWORD=check "$1" > /dev/null
api() {
  curl -fsS --max-time 10 -u check:check "http://127.0.0.1:29645$1" ${2:+-d "$2"}
}
for _ in $(seq 60); do
  if api / > /dev/null 2>&1; then break; fi
  sleep 1
done
api /api/v1/actions '{"action":"add_input","name":"Tone","source":{"type":"audio","path":"tone.wav","playback":{"playing":true,"looping":true}}}'
api /api/v1/actions '{"action":"start_recording","path":"take.mp4"}'
sleep 5
api /api/v1/diagnostics
echo
docker stop --time 30 "$name" > /dev/null
test "$(docker inspect -f '{{.State.ExitCode}}' "$name")" = 0

ffprobe -v error -count_frames -show_entries stream=codec_name,nb_read_frames -of csv "$folder/take.mp4" |
  tee "$folder/streams"
grep -q aac "$folder/streams"
frames=$(sed -n 's/^stream,h264,//p' "$folder/streams")
test "$frames" -gt 60
