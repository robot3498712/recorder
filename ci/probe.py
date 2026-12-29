"""Check every presentation timestamp as well as the stream's advertised rate."""
import json
import math
import subprocess
import sys
from array import array
from fractions import Fraction
from pathlib import Path


def probe(path, *args):
    return json.loads(subprocess.check_output(
        ["ffprobe", "-v", "error", "-of", "json", *args, path]))


path, label, size, rate, length, sound = sys.argv[1:]
fps = int(rate)
seconds = int(length)
streams = probe(path, "-show_streams")["streams"]
video, = [s for s in streams if s["codec_type"] == "video"]
assert video["codec_name"] == "h264" and video["profile"] == "High", video
assert video["pix_fmt"] == "yuv420p"
assert f"{video['width']}x{video['height']}" == size
assert video["color_range"] == "tv"
for key in ("color_space", "color_transfer", "color_primaries"):
    assert video[key] == "bt709", (key, video[key])
for key in ("avg_frame_rate", "r_frame_rate"):
    assert Fraction(video[key]) == fps, (key, video[key])

packets = probe(path, "-select_streams", "v:0", "-show_packets",
                "-show_entries", "packet=pts,duration")["packets"]
pts = sorted(int(p["pts"]) for p in packets)
base = Fraction(video["time_base"])
assert len(pts) >= fps // 2, "recording too short"
assert all((b-a)*base == Fraction(1, fps) for a, b in zip(pts, pts[1:])), "irregular frame times"
assert all(int(p["duration"])*base == Fraction(1, fps) for p in packets)
duration = float(video["duration"])
assert abs(duration-len(pts)/fps) < .001
if seconds:
    assert len(pts) == seconds*fps
else:
    assert .5 <= duration <= 12, duration

audio = [s for s in streams if s["codec_type"] == "audio"]
report = [f"video={size} H.264 High BT.709 limited", f"fps={fps}",
          f"frames={len(pts)}", f"duration={duration}"]
if sound == "tone":
    a, = audio
    assert a["codec_name"] == "aac" and int(a["sample_rate"]) == 48000 and a["channels"] == 2
    assert abs(float(a["duration"])-duration) < .1
    # Measure just the injected frequency, not noise or an arbitrary nonzero sample.
    data = subprocess.check_output(["ffmpeg", "-v", "error", "-i", path, "-map", "0:a:0",
                                    "-ac", "1", "-f", "s16le", "-"])
    samples = array("h", data)
    def amplitude(chunk):
        terms = [2*math.pi*997*i/48000 for i in range(len(chunk))]
        return 2*math.hypot(*(sum(x*f(t) for x,t in zip(chunk, terms))
                              for f in (math.cos, math.sin))) / len(chunk) / 32768
    levels = [amplitude(samples[i:i+4800]) for i in range(9600, len(samples)-4800, 4800)]
    assert levels and sum(v > .03 for v in levels) >= .7*len(levels), "997 Hz tone missing"
    report.append(f"audio=AAC stereo 48000, peak 997 Hz amplitude {max(levels):.3f}")
else:
    assert not audio
Path("out", label+".probe.txt").write_text("\n".join(report)+"\n")
print(label, *report)
