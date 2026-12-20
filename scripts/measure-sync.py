"""Decode the flash and tone from Mixora's stability fixtures with FFmpeg."""
import json
import subprocess
import sys


def scan(path, video):
    # Keep the streams on the same time base. FFmpeg's printed pts_time loses
    # sub-frame precision after several hours, so parse integer microseconds.
    if video:
        options = [
            "-an", "-vf", "settb=AVTB,crop=4:4:958:538,signalstats,"
            "metadata=print:key=lavfi.signalstats.YAVG:file=-",
            "-fps_mode", "passthrough", "-enc_time_base", "filter",
        ]
    else:
        options = [
            "-vn", "-af", "asettb=AVTB,astats=reset=1:metadata=1,"
            "ametadata=print:key=lavfi.astats.Overall.Peak_level:file=-",
        ]
    edges = []
    previous = None
    high = False
    count = backwards = duplicates = gap = 0
    with subprocess.Popen(
        ["ffmpeg", "-v", "error", "-xerror", "-i", path, *options, "-f", "null", "-"],
        stdout=subprocess.PIPE, text=True,
    ) as proc:
        for line in proc.stdout:
            if line.startswith("frame:"):
                pts = int(line.split("pts:")[1].split()[0])
                if previous is not None:
                    backwards += pts < previous
                    duplicates += pts == previous
                    gap = max(gap, pts - previous)
                previous = pts
                count += 1
            elif line.startswith("lavfi."):
                active = float(line.split("=")[1]) > (205 if video else -20)
                # A brief dropout inside a 200 ms pulse is not a new marker.
                if active and not high and (not edges or previous - edges[-1] > 400_000):
                    edges.append(previous)
                high = active
    if proc.returncode or not edges:
        raise RuntimeError(f"Could not decode markers in {path}, video={video}")
    print(json.dumps(dict(video=video, frames=count, backwards=backwards,
                          duplicates=duplicates, largest_gap_us=gap, pulses=len(edges))))
    return edges, not (backwards or duplicates)


def measure(path, seconds):
    print(path, flush=True)
    flashes, video_ok = scan(path, True)
    tones, audio_ok = scan(path, False)
    # Match once within half a period. Report unmatched markers separately so
    # missing pulses cannot shift every subsequent measurement by one second.
    offsets = []
    index = 0
    for flash in flashes:
        while index < len(tones) and tones[index] < flash - 500_000:
            index += 1
        if index < len(tones) and tones[index] < flash + 500_000:
            offsets.append(tones[index] - flash)
            index += 1
    if not offsets:
        raise RuntimeError("No paired markers")
    print(json.dumps(dict(paired=len(offsets), first_audio_minus_video_us=offsets[0],
                          last_audio_minus_video_us=offsets[-1],
                          worst_drift_us=max(abs(v - offsets[0]) for v in offsets))))
    return video_ok and audio_ok and len(offsets) >= seconds - 1


if __name__ == "__main__":
    results = [measure(path, int(sys.argv[1])) for path in sys.argv[2:]]
    sys.exit(0 if results and all(results) else 1)
