// An animated GIF in a window, once per renderer: shown, it presents frames at its
// own 100 ms delays (not every vsync) and both of its pictures; paused, moved off
// screen, in a hidden or minimized window, or (Windows) under another window it
// presents none. With TARVE_REDUCED_MOTION=1 it shows its first picture and
// presents no frames.
// bun scripts/smoke-animated-image.tsx
import { strict as assert } from "node:assert";
import { mkdir } from "node:fs/promises";
import { resolve } from "node:path";
import { Image, Window, createTestRenderer, readPngRgba } from "@tarve/core-internal";
import { smokeRendererModes } from "./smoke-renderer-modes";

const requestedRenderer = process.env.TARVE_SMOKE_RENDERER;

if (!requestedRenderer) {
  const script = resolve(import.meta.dir, "smoke-animated-image.tsx");
  for (const mode of smokeRendererModes()) {
    for (const reduced of ["0", "1"]) {
      const env: NodeJS.ProcessEnv = { ...process.env, TARVE_SMOKE_RENDERER: mode.renderer, TARVE_SMOKE_LABEL: mode.label, TARVE_REDUCED_MOTION: reduced };
      if (mode.wgpuBackend) env.WGPU_BACKEND = mode.wgpuBackend;
      else delete env.WGPU_BACKEND;
      const child = Bun.spawn([process.execPath, script], { cwd: resolve(import.meta.dir, ".."), env, stdout: "inherit", stderr: "inherit" });
      assert.equal(await child.exited, 0, `Animated image ${mode.label} smoke failed (reduced motion ${reduced}).`);
    }
  }
} else {
  const renderer = requestedRenderer === "gpu" ? "gpu" : "cpu";
  const reduced = process.env.TARVE_REDUCED_MOTION === "1";
  const label = `${process.env.TARVE_SMOKE_LABEL ?? renderer}${reduced ? "-reduced-motion" : ""}`;
  // 1x1, red then green for 100 ms each, looping forever: one LZW code per frame.
  const frame = (code: number) => [0x21, 0xf9, 4, 0, 10, 0, 0, 0, 0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, code, 1, 0];
  const gif = Uint8Array.from([
    ...Buffer.from("GIF89a"), 1, 0, 1, 0, 0x80, 0, 0, 255, 0, 0, 0, 255, 0,
    0x21, 0xff, 11, ...Buffer.from("NETSCAPE2.0"), 3, 1, 0, 0, 0,
    ...frame(0x44), ...frame(0x4c), 0x3b,
  ]);
  let paused = false;
  let top = 20;
  const errors: string[] = [];
  // Above the desktop's own windows, which would cover it and stop it playing.
  const test = await createTestRenderer(() => (
    <Window title="Tarve animated image smoke" position={{ x: 100, y: 100 }} width={240} height={160} level="alwaysOnTop" style={{ background: "#ffffff" }}>
      <Image id="gif" src={gif} paused={paused} width={80} height={80} style={{ position: "absolute", left: 20, top }} />
    </Window>
  ), { renderer, onError: event => errors.push(event.error.message) });

  const framesOver = async (ms: number) => {
    const before = (await test.inspect()).frames;
    await Bun.sleep(ms);
    return (await test.inspect()).frames - before;
  };
  const settle = async () => {
    test.app.update();
    await Bun.sleep(400);
  };
  await mkdir(resolve("work"), { recursive: true });
  const capturePath = resolve(`work/animated-image-${label}.png`);
  /** The colours seen at the image's centre over `count` captures. */
  const pictures = async (count: number) => {
    const seen = new Set<string>();
    const { scale } = await test.inspect();
    for (let index = 0; index < count; index++) {
      await test.capture(capturePath);
      const png = await readPngRgba(capturePath);
      const offset = (Math.round(60 * scale) * png.width + Math.round(60 * scale)) * 4;
      const [r, g, b] = [png.rgba[offset]!, png.rgba[offset + 1]!, png.rgba[offset + 2]!];
      seen.add(r > 200 && g < 60 && b < 60 ? "red" : g > 200 && r < 60 && b < 60 ? "green" : `${r},${g},${b}`);
      await Bun.sleep(45);
    }
    return [...seen].sort();
  };

  try {
    await Bun.sleep(500);
    if (reduced) {
      const still = await framesOver(1000);
      assert.equal(still, 0, `${label}: an animated image presented ${still} frames under reduced motion`);
      assert.deepEqual(await pictures(6), ["red"], `${label}: reduced motion shows the first picture`);
      console.log(`[tarve smoke:animated-image] PASS ${label} (first picture, no frames)`);
    } else {
      const playing = await framesOver(1000);
      assert.ok(playing >= 5 && playing <= 25, `${label}: a 100 ms animation presented ${playing} frames in a second`);
      assert.deepEqual(await pictures(12), ["green", "red"], `${label}: both pictures are shown`);

      paused = true;
      await settle();
      const whilePaused = await framesOver(1000);
      assert.equal(whilePaused, 0, `${label}: a paused image presented ${whilePaused} frames`);

      paused = false;
      top = 400;
      await settle();
      const offScreen = await framesOver(1000);
      assert.equal(offScreen, 0, `${label}: an image off screen presented ${offScreen} frames`);

      top = 20;
      await settle();
      test.app.hide();
      await Bun.sleep(500);
      const hidden = await framesOver(1000);
      assert.equal(hidden, 0, `${label}: an image in a hidden window presented ${hidden} frames`);

      test.app.show();
      await Bun.sleep(500);
      const again = await framesOver(1000);
      assert.ok(again >= 5 && again <= 25, `${label}: shown again, it presented ${again} frames in a second`);

      test.app.minimize();
      await Bun.sleep(500);
      const minimized = await framesOver(1000);
      assert.equal(minimized, 0, `${label}: an image in a minimized window presented ${minimized} frames`);
      test.app.show();
      await Bun.sleep(500);

      // Winit tells no window it is covered on Windows; the runtime works it out itself.
      let covered: number | undefined;
      let uncovered: number | undefined;
      if (process.platform === "win32") {
        const cover = test.app.openWindow(() => (
          <Window title="Cover" position={{ x: 40, y: 40 }} width={400} height={320} level="alwaysOnTop" activation="never" style={{ background: "#000000" }} />
        ), { id: "cover", renderer });
        await cover.ready;
        await Bun.sleep(500);
        covered = await framesOver(1000);
        assert.equal(covered, 0, `${label}: an image in a window under another presented ${covered} frames`);
        cover.close();
        await cover.closed;
        await Bun.sleep(500);
        uncovered = await framesOver(1000);
        assert.ok(uncovered >= 5 && uncovered <= 25, `${label}: uncovered, it presented ${uncovered} frames in a second`);
      }
      console.log(`[tarve smoke:animated-image] PASS ${label} ${JSON.stringify({ playing, whilePaused, offScreen, hidden, again, minimized, covered, uncovered })}`);
    }
    assert.deepEqual(errors, []);
  } finally {
    test.close();
    await test.app.closed;
  }
}
