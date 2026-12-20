# Time per frame of the CPU Lottie renderers the plugin could have used, on the fixtures, at the
# size and in the rounds the plugin's own bench (native/examples/bench.rs) takes, each on one
# thread: ThorVG (dotLottie's renderer, C++) and rlottie (Samsung's, C++). The call overhead of
# Python's ctypes (a few microseconds) is inside the times. With `accuracy`, their frames of
# fixtures/cc0 against After Effects' instead, measured as the plugin's tests measure its own
# (native/src/tests.rs): the share of pixels that differ by more than 40/255 over white.
#   pip install thorvg-python==1.1.4 rlottie-python==1.3.8 pillow
#   python plugins/lottie/scripts/compare-renderers.py [size] [rounds]
#   python plugins/lottie/scripts/compare-renderers.py accuracy
import json
import pathlib
import sys
import time

import rlottie_python
import thorvg_python as tvg
from PIL import Image

FIXTURES = pathlib.Path(__file__).resolve().parent.parent / "fixtures"
NAMES = ["shapes", "gradient-trim", "matte-precomp", "repeater", "busy"]
accuracy = sys.argv[1:] == ["accuracy"]
size = int(sys.argv[1]) if len(sys.argv) > 1 and not accuracy else 256
rounds = int(sys.argv[2]) if len(sys.argv) > 2 else 3


def report(renderer, name, frames, times):
    times.sort()
    mean = sum(times) / len(times)
    p95 = times[min(len(times) * 95 // 100, len(times) - 1)]
    print(f"{renderer}\t{name}\t{size}\t{frames}\t{mean:.3f}\t{p95:.3f}\t{times[-1]:.3f}", flush=True)


def thorvg(engine, name, source, data):
    canvas = tvg.SwCanvas(engine)
    canvas.set_target(size, size, cs=tvg.Colorspace.ABGR8888S)
    animation = tvg.LottieAnimation(engine)
    picture = animation.get_picture()
    picture.load_data(source, "lottie+json", None, True)
    picture.set_size(size, size)
    canvas.add(picture)
    count = int(data["op"] - data["ip"])
    times = []
    for round_ in range(rounds + 1):
        for frame in range(count):
            start = time.perf_counter()
            # ThorVG skips a frame it is already on: step through half a frame first.
            animation.set_frame(frame + 0.5 if frame == 0 and round_ else frame)
            animation.set_frame(frame)
            canvas.update()
            canvas.draw(True)
            canvas.sync()
            if round_:
                times.append((time.perf_counter() - start) * 1000)
    report("thorvg", name, count, times)


def rlottie(name, source):
    animation = rlottie_python.LottieAnimation.from_data(source.decode())
    count = animation.lottie_animation_get_totalframe()
    times = []
    for round_ in range(rounds + 1):
        for frame in range(count):
            start = time.perf_counter()
            animation.lottie_animation_render(frame, width=size, height=size)
            if round_:
                times.append((time.perf_counter() - start) * 1000)
    report("rlottie", name, count, times)


def differing(actual, expected):
    """Percentage of pixels whose colour over white differs by more than 40 in a channel."""
    def over_white(pixels, at):
        alpha = pixels[at + 3] / 255
        return [pixels[at + c] * alpha + 255 * (1 - alpha) for c in range(3)]
    a, b = actual.tobytes(), expected.tobytes()
    different = sum(1 for at in range(0, len(a), 4) if any(abs(x - y) > 40 for x, y in zip(over_white(a, at), over_white(b, at))))
    return 100 * different / (len(a) // 4)


def thorvg_frame(engine, source, frame, width, height):
    canvas = tvg.SwCanvas(engine)
    canvas.set_target(width, height, cs=tvg.Colorspace.ABGR8888S)
    animation = tvg.LottieAnimation(engine)
    picture = animation.get_picture()
    picture.load_data(source, "lottie+json", None, True)
    picture.set_size(width, height)
    canvas.add(picture)
    animation.set_frame(frame)
    canvas.update()
    canvas.draw(True)
    canvas.sync()
    return canvas.get_pillow().convert("RGBA")


def rlottie_frame(source, frame, width, height):
    animation = rlottie_python.LottieAnimation.from_data(source.decode())
    return animation.render_pillow_frame(frame_num=int(frame), width=width, height=height).convert("RGBA")


if accuracy:
    engine = tvg.Engine(threads=0)
    print("reference\tthorvg_%\trlottie_%")
    for reference in sorted((FIXTURES / "cc0").glob("*.png")):
        name, frame = reference.stem.rsplit("@", 1)
        source = (FIXTURES / "cc0" / f"{name}.json").read_bytes()
        expected = Image.open(reference).convert("RGBA")
        width, height = expected.size
        data = json.loads(source)
        thorvg = differing(thorvg_frame(engine, source, float(frame) - data["ip"], width, height), expected)
        rlottie = differing(rlottie_frame(source, float(frame) - data["ip"], width, height), expected)
        print(f"{reference.stem}\t{thorvg:.2f}\t{rlottie:.2f}", flush=True)
    sys.exit(0)

print("renderer\tfixture\tsize\tframes\tmean_ms\tp95_ms\tmax_ms")
engine = tvg.Engine(threads=0)
for name in NAMES:
    source = (FIXTURES / f"{name}.json").read_bytes()
    data = json.loads(source)
    thorvg(engine, name, source, data)
    rlottie(name, source)
