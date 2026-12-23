"""Decode the flash and tone from Mixora's stability fixtures with FFmpeg."""
import json
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path


def count_frame_ids(path, expected):
    """Measure missing source pictures independently of output timestamps."""
    previous = None
    missing = repeated = invalid = reversed_ids = count = 0
    examples = []
    with Path(path).open("rb") as raw:
        while cells := raw.read(12):
            count += 1
            if len(cells) != 12 or cells[-1] < 192 or any(64 < v < 192 for v in cells):
                invalid += 1
                continue
            number = sum(1 << bit for bit, v in enumerate(cells[:11]) if v >= 192)
            if number >= 1800:
                invalid += 1
                continue
            if previous is not None:
                step = (number - previous) % 1800
                if not step:
                    repeated += 1
                elif step > 900:
                    reversed_ids += 1
                elif step > 1:
                    missing += step - 1
                    if len(examples) < 10:
                        examples.append(dict(output_frame=count, first_missing=(previous + 1) % 1800,
                                             skipped=step - 1))
            previous = number
    print(json.dumps(dict(decoded_ids=count, missing_source_frames=missing,
                          repeated_source_frames=repeated, invalid_ids=invalid,
                          reversed_ids=reversed_ids, examples=examples)), flush=True)
    return count == expected and count > 0 and not (missing or repeated or invalid or reversed_ids)


def scan(path, video):
    # Keep the streams on the same time base. FFmpeg's printed pts_time loses
    # sub-frame precision after several hours, so parse integer microseconds.
    if video:
        options = [
            "-filter_complex",
            "[0:v:0]split=2[code][marker];"
            "[code]crop=384:4:768:446,scale=12:1:flags=area,format=gray[ids];"
            "[marker]settb=AVTB,crop=4:4:958:538,signalstats,"
            "metadata=print:key=lavfi.signalstats.YAVG:file=-[pulse]",
            "-map", "[ids]", "-fps_mode", "passthrough", "-enc_time_base", "filter",
            "-f", "rawvideo", "-y", path + ".ids",
            "-map", "[pulse]",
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
    valid = not video or count_frame_ids(path + ".ids", count)
    return edges, valid and not (backwards or duplicates)


def measure(path, seconds):
    with ThreadPoolExecutor() as pool:
        video, audio = pool.map(lambda video: scan(path, video), (True, False))
    print(path, flush=True)
    flashes, video_ok = video
    tones, audio_ok = audio
    offsets = match_markers(flashes, tones)
    if not offsets:
        raise RuntimeError("No paired markers")
    print(json.dumps(dict(paired=len(offsets), first_audio_minus_video_us=offsets[0],
                          last_audio_minus_video_us=offsets[-1],
                          unmatched_video=len(flashes) - len(offsets),
                          unmatched_audio=len(tones) - len(offsets),
                          worst_drift_us=max(abs(v - offsets[0]) for v in offsets))))
    return video_ok and audio_ok and len(offsets) >= seconds - 1


def match_markers(flashes, tones):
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
    return offsets


if __name__ == "__main__":
    results = [measure(path, int(sys.argv[1])) for path in sys.argv[2:]]
    sys.exit(0 if results and all(results) else 1)
