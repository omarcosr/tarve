import { afterEach, describe, expect, test } from "bun:test";
import { Column, View, Window } from "./components";
import { memo } from "./memo";
import { compileTree } from "./reconciler";
import { tw } from "./tailwind";
import { environmentKey, setEnvironment, setSafeArea, trackViewport, viewport } from "./viewport";

const desktop = { fontScale: 1, reducedMotion: false, pointer: "fine" as const };
afterEach(() => setEnvironment(desktop));

describe("viewport", () => {
  test("portrait and landscape fold by the window's shape", () => {
    const view = (width: number, height: number) => compileTree(
      <Window><View id="box" style={{ width: 1, portrait: { width: 10 }, landscape: { width: 20 } }} /></Window>,
      false, "auto", [], undefined, true, { width, height });
    const tall = view(400, 800);
    expect(tall.nodes.get("box")!.style.width).toBe(10);
    expect(tall.document.root.reportSize).toBe(true);
    expect(view(800, 400).nodes.get("box")!.style.width).toBe(20);
  });

  test("viewport units resolve to px for the window and report its size", () => {
    const view = (width: number, height: number) => compileTree(
      <Window><View id="hero" style={{ height: "50vh", width: "100vw", minHeight: "10vmin", padding: { top: "5vh" as never, left: 8 }, lg: { maxWidth: "80vw" } }} /></Window>,
      false, "auto", [], undefined, true, { width, height });
    const wide = view(1200, 800);
    expect(wide.nodes.get("hero")!.style).toMatchObject({ height: 400, width: 1200, minHeight: 80, padding: { top: 40, left: 8 }, maxWidth: 960 });
    expect(wide.document.root.reportSize).toBe(true);
    expect(view(600, 1000).nodes.get("hero")!.style).toMatchObject({ height: 500, width: 600, minHeight: 60 });
  });

  test("pointer and motion variants fold by the system environment", () => {
    const style = { minHeight: 32, pointerCoarse: { minHeight: 48 }, motionReduce: { opacity: 1 }, motionSafe: { opacity: 0.5 } };
    const view = () => compileTree(<Window><View id="target" style={style} /></Window>).nodes.get("target")!.style;
    expect(view()).toMatchObject({ minHeight: 32, opacity: 0.5 });
    setEnvironment({ fontScale: 1.5, reducedMotion: true, pointer: "coarse" });
    expect(view()).toMatchObject({ minHeight: 48, opacity: 1 });
  });

  test("a memoized subtree with environment variants recompiles when the environment changes", () => {
    let renders = 0;
    const Target = memo(() => { renders++; return <Column id="target" style={{ padding: 4, pointerCoarse: { padding: 12 } }} />; });
    const scope = {};
    const view = () => compileTree(<Window><Target /></Window>, false, "auto", [], scope, true, { width: 400, height: 800 });
    expect(view().nodes.get("target")!.style.padding).toBe(4);
    view();
    expect(renders).toBe(1);
    setEnvironment({ fontScale: 1, reducedMotion: false, pointer: "coarse" });
    expect(view().nodes.get("target")!.style.padding).toBe(12);
    expect(renders).toBe(2);
  });

  test("viewport() reports the size, shape and environment, and what a render read", () => {
    setEnvironment({ fontScale: 1.3, reducedMotion: false, pointer: "coarse" });
    const read = trackViewport({ width: 411, height: 860 }, () => viewport());
    const none = { top: 0, right: 0, bottom: 0, left: 0 };
    expect(read.value).toEqual({
      width: 411, height: 860, orientation: "portrait", pointer: "coarse", fontScale: 1.3, reducedMotion: false,
      safeArea: none, insets: { systemBars: none, displayCutout: none, keyboard: none },
    });
    expect(read.readSize && read.readEnvironment && read.readSafeArea).toBe(true);
    expect(trackViewport({ width: 1, height: 1 }, () => 0).readSize).toBe(false);
    expect(environmentKey()).toBe("1.3|false|coarse|false||");
  });

  test("a memoized subtree that reads viewport() recompiles on any resize", () => {
    let renders = 0;
    const Size = memo(() => { renders++; return <View id="size" style={{ width: viewport().width / 2 }} />; });
    const scope = {};
    const view = (width: number) => trackViewport({ width, height: 600 }, () =>
      compileTree(<Window><Size /></Window>, false, "auto", [], scope, true, { width, height: 600 })).value;
    expect(view(400).nodes.get("size")!.style.width).toBe(200);
    expect(view(400).document.root.reportSize).toBe(true);
    expect(renders).toBe(1);
    expect(view(420).nodes.get("size")!.style.width).toBe(210);
    expect(renders).toBe(2);
  });

  // Before any other safe area of the run: the one an app starts with.
  test("the all-zero safe area Android reports while nothing covers the window renders nothing again", () => {
    let renders = 0;
    const Padded = memo(() => { renders++; return <View id="padded" style={{ padding: { top: viewport().safeArea.top } }} />; });
    const scope = {};
    const view = () => trackViewport({ width: 400, height: 800 }, () =>
      compileTree(<Window><Padded /></Window>, false, "auto", [], scope, true, { width: 400, height: 800 }));
    view();
    const none = { top: 0, right: 0, bottom: 0, left: 0 };
    setSafeArea({ safeArea: none, systemBars: none, displayCutout: none, keyboard: none });
    view();
    expect(renders).toBe(1);
  });

  test("the safe area Android reports reaches viewport(), and a memoized subtree that read it recompiles when it changes", () => {
    const area = (top: number, bottom: number) => ({
      safeArea: { top, right: 0, bottom, left: 0 }, systemBars: { top: 24, right: 0, bottom: 16, left: 0 },
      displayCutout: { top, right: 0, bottom: 0, left: 0 }, keyboard: { top: 0, right: 0, bottom, left: 0 },
    });
    try {
      setSafeArea(area(30, 16));
      expect(viewport().safeArea).toEqual({ top: 30, right: 0, bottom: 16, left: 0 });
      expect(viewport().insets.systemBars).toEqual({ top: 24, right: 0, bottom: 16, left: 0 });
      let renders = 0;
      const Padded = memo(() => { renders++; return <View id="padded" style={{ padding: { top: viewport().safeArea.top, bottom: viewport().safeArea.bottom } }} />; });
      const scope = {};
      const view = () => trackViewport({ width: 400, height: 800 }, () =>
        compileTree(<Window><Padded /></Window>, false, "auto", [], scope, true, { width: 400, height: 800 }));
      const first = view();
      expect(first.readSafeArea).toBe(true);
      expect(first.value.nodes.get("padded")!.style.padding).toMatchObject({ top: 30, bottom: 16 });
      view();
      expect(renders).toBe(1);
      // The same insets again: nothing renders again.
      setSafeArea(area(30, 16));
      view();
      expect(renders).toBe(1);
      // The keyboard came up: same window size, a deeper bottom inset.
      setSafeArea(area(30, 320));
      expect(view().value.nodes.get("padded")!.style.padding).toMatchObject({ top: 30, bottom: 320 });
      expect(renders).toBe(2);
    } finally {
      setSafeArea({});
    }
  });

  test("Tailwind's orientation, pointer and motion variants", () => {
    expect(tw("portrait:flex-col landscape:flex-row pointer-coarse:min-h-12 pointer-fine:min-h-8 motion-reduce:transition-none motion-safe:opacity-50")).toMatchObject({
      portrait: { direction: "column" }, landscape: { direction: "row" },
      pointerCoarse: { minHeight: 48 }, pointerFine: { minHeight: 32 },
      motionSafe: { opacity: 0.5 },
    });
  });
});
