# Reference frames of the fixtures, drawn by ThorVG (the renderer of LottieFiles' dotLottie
# players), an implementation independent of velato: fixtures/reference/<name>@<frame>.png at the
# animation's own size, straight-alpha RGBA over transparency. The plugin's tests compare its
# frames with them.
#   pip install thorvg-python==1.1.4 pillow
#   python plugins/lottie/scripts/reference-frames.py
import json
import pathlib

import thorvg_python as tvg

FIXTURES = pathlib.Path(__file__).resolve().parent.parent / "fixtures"
NAMES = ["shapes", "gradient-trim", "matte-precomp", "repeater", "busy"]


def frames(animation):
    first, end = animation["ip"], animation["op"]
    return [first, (first + end) // 2, end - 1]


def main():
    out = FIXTURES / "reference"
    out.mkdir(exist_ok=True)
    engine = tvg.Engine(threads=0)
    for name in NAMES:
        source = (FIXTURES / f"{name}.json").read_bytes()
        data = json.loads(source)
        width, height = data["w"], data["h"]
        for frame in frames(data):
            canvas = tvg.SwCanvas(engine)
            canvas.set_target(width, height, cs=tvg.Colorspace.ABGR8888S)
            animation = tvg.LottieAnimation(engine)
            picture = animation.get_picture()
            if picture.load_data(source, "lottie+json", None, True) != tvg.Result.SUCCESS:
                raise SystemExit(f"ThorVG could not read {name}.json")
            picture.set_size(width, height)
            canvas.add(picture)
            animation.set_frame(frame - data["ip"])
            canvas.update()
            canvas.draw(True)
            canvas.sync()
            target = out / f"{name}@{frame}.png"
            canvas.get_pillow().save(target)
            print(target.relative_to(FIXTURES.parent))


main()
