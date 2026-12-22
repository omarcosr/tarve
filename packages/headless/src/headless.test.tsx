import { describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { deflateSync, inflateSync } from "node:zlib";
import { AnimatePresence, Button, Card, Code, Column, Image, Input, Markdown, OffscreenCanvas, Pressable, Row, Spinner, Svg, Text, View, Window, createApp, createImageBitmap, darkTheme, lightTheme, memo, readPngRgba, signal, store, viewport, type MotionEasing, type RgbaImage, type Style, type TextSelectionRange } from "@tarve/core";
import { installClock } from "@tarve/test";
import { HeadlessBridge, createHeadlessApp, createHeadlessTestRenderer, loadHeadlessRuntime, matchImageSnapshot, renderToPng, renderToRgba } from "./index";

const snapshots = resolve(import.meta.dirname, "../__snapshots__");

function pixel(image: RgbaImage, x: number, y: number): [number, number, number] {
  const i = (Math.round(y) * image.width + Math.round(x)) * 4;
  return [image.rgba[i]!, image.rgba[i + 1]!, image.rgba[i + 2]!];
}

function inkWithin(image: RgbaImage, x0: number, y0: number, x1: number, y1: number): number {
  const background = pixel(image, 0, 0);
  let ink = 0;
  for (let y = Math.max(0, y0); y < Math.min(image.height, y1); y++) {
    for (let x = Math.max(0, x0); x < Math.min(image.width, x1); x++) {
      const [r, g, b] = pixel(image, x, y);
      if (Math.abs(r - background[0]) + Math.abs(g - background[1]) + Math.abs(b - background[2]) > 48) ink++;
    }
  }
  return ink;
}

function settingsCard() {
  return (
    <Window title="Settings" width={360} height={220} theme={darkTheme}>
      <Column flex={1} align="center" justify="center" padding={24}>
        <Card style={{ width: 300 }}>
          <Column gap={12} padding={16}>
            <Text size={16} weight={600}>Workspace</Text>
            <Text size={13}>Rendered by Tarve without a window.</Text>
            <Row gap={8} justify="end">
              <Button variant="outline">Cancel</Button>
              <Button>Save</Button>
            </Row>
          </Column>
        </Card>
      </Column>
    </Window>
  );
}

describe("@tarve/headless", () => {
  test("renders a component tree to pixels at the requested size and scale", async () => {
    const image = await renderToRgba(<Button>Save</Button>, { width: 200, height: 100, scale: 2 });
    expect(image.width).toBe(400);
    expect(image.height).toBe(200);
    expect(inkWithin(image, 0, 0, 400, 200)).toBeGreaterThan(200);
  });

  test("the same view renders to the same bytes every time", async () => {
    const first = await renderToPng(settingsCard);
    const second = await renderToPng(settingsCard);
    expect(Buffer.from(first).equals(Buffer.from(second))).toBe(true);
  });

  test("the WebAssembly runtime's zlib streams are node:zlib's", async () => {
    const { zlib } = await loadHeadlessRuntime();
    const data = new Uint8Array(5000).map((_, i) => (i * 7) % 13);
    expect(Buffer.from(inflateSync(zlib.deflate(data, 9))).equals(Buffer.from(data))).toBe(true);
    expect(Buffer.from(zlib.inflate(deflateSync(data))).equals(Buffer.from(data))).toBe(true);
    expect(() => zlib.inflate(new Uint8Array([1, 2, 3]))).toThrow(/invalid zlib data/);
  });

  test("matches its stored image snapshot", async () => {
    await matchImageSnapshot(await renderToRgba(settingsCard, { scale: 2 }), join(snapshots, "settings-card.png"));
  });

  test("clicks, typing and inspect drive the real native tree", async () => {
    let clicks = 0;
    let value = "";
    const renderer = await createHeadlessTestRenderer(() => (
      <Window width={320} height={200}>
        <Column gap={8} padding={16}>
          <Button id="add" onClick={() => clicks++}>Clicked {String(clicks)}</Button>
          <Input id="name" value={value} placeholder="Name" onChange={(next) => (value = next)} />
        </Column>
      </Window>
    ));
    try {
      await renderer.getById("add").click();
      await renderer.getById("add").click();
      await renderer.getByRole("button", { name: "Clicked 2" }).waitFor();
      await renderer.getById("name").click();
      renderer.app.debug({ type: "input", action: "text", text: "Ada" });
      await renderer.getByText("Ada").waitFor();
      expect(clicks).toBe(2);
      expect(value).toBe("Ada");
      const snapshot = await renderer.inspect();
      expect(snapshot.focused).toBe("name");
      expect(snapshot.width).toBe(320);
    } finally {
      renderer.close();
    }
  });

  test("separate Locator clicks are single clicks, on a frozen clock too", async () => {
    const counts: number[] = [];
    let doubles = 0;
    let value = "hello world";
    const renderer = await createHeadlessTestRenderer(() => (
      <Window width={400} height={200}>
        <Column gap={8} padding={16}>
          <Pressable id="pad" style={{ width: 100, height: 40 }} onClick={event => counts.push(event.clickCount)} onDoubleClick={() => doubles++} />
          <Input id="field" style={{ width: 300 }} value={value} onChange={(next) => (value = next)} />
        </Column>
      </Window>
    ));
    try {
      await renderer.getById("pad").click();
      await renderer.getById("pad").click();
      await renderer.getById("field").click();
      await renderer.getById("field").click();
      renderer.app.debug({ type: "input", action: "text", text: "Z" });
      await renderer.getByText("hello worldZ").waitFor();
      expect(counts).toEqual([1, 1]);
      expect(doubles).toBe(0);
    } finally {
      renderer.close();
    }
  });

  test("a text field's editing API selects, replaces as one undo step and reports selections", async () => {
    let value = "hello world";
    const changes: string[] = [];
    const selections: TextSelectionRange[] = [];
    const renderer = await createHeadlessTestRenderer(() => (
      <Window width={400} height={200}>
        <Column gap={8} padding={16}>
          <Input id="field" style={{ width: 300 }} value={value} inputMode="email" enterKeyHint="send" autoCorrect="off"
            onChange={(next) => { value = next; changes.push(next); }} onSelectionChange={(selection) => selections.push(selection)} />
        </Column>
      </Window>
    ));
    try {
      const field = renderer.app.textField("field");
      expect(field.selection()).toBeNull();
      field.setSelectionRange(6, 11, "backward");
      await renderer.waitFor(snapshot => snapshot.focused === "field");
      expect(field.selection()).toEqual({ start: 6, end: 11, direction: "backward" });
      await renderer.waitFor(() => selections.length > 0);
      expect(selections.at(-1)).toEqual({ start: 6, end: 11, direction: "backward" });
      field.insertText("thére");
      await renderer.getByText("hello thére").waitFor();
      expect(changes).toEqual(["hello thére"]);
      expect(field.selection()).toEqual({ start: 11, end: 11, direction: "none" });
      await renderer.getById("field").press("Undo");
      await renderer.getByText("hello world").waitFor();
      expect(changes).toEqual(["hello thére", "hello world"]);
      // UTF-16 offsets: the emoji is two.
      field.setRangeText("👋", 0, 5, "select");
      await renderer.getByText("👋 world").waitFor();
      expect(field.selection()).toEqual({ start: 0, end: 2, direction: "forward" });
      await renderer.waitFor(() => selections.at(-1)?.end === 2);
      expect(selections.at(-1)).toEqual({ start: 0, end: 2, direction: "forward" });
    } finally {
      renderer.close();
    }
  });

  // The website playground runs this build: without the native "markdown" and "syntax"
  // features a Markdown shows its raw source and Code has no highlighting.
  test("CSS colour filters recolour boxes and their children with the Filter Effects matrices, in written order", async () => {
    // Expected colours: the Filter Effects 1 matrices on sRGB channels, as Chrome applies the shorthands.
    const box = (style: Record<string, unknown>, child?: Record<string, unknown>) => (
      <View style={{ width: 40, height: 40, ...style }}>{child ? <View style={{ width: 20, height: 20, ...child }} /> : null}</View>
    );
    const image = await renderToRgba(
      <Window width={320} height={60} style={{ background: "#ffffff" }}>
        <Row gap={0}>
          {box({ background: "#2563eb", filter: "grayscale(1)" })}
          {box({ background: "#16a34a", filter: "invert(100%)" })}
          {box({ background: "#ffffff", filter: "sepia()" })}
          {box({ background: "#ff0000", filter: "hue-rotate(180deg)" })}
          {box({ background: "#ff0000", filter: "brightness(0.5) invert(1)" })}
          {box({ background: "#ff0000", filter: "invert(1) brightness(0.5)" })}
          {box({ background: "#ffffff", filter: "invert(1)" }, { background: "#ff0000" })}
          {box({ background: "#ffffff", filter: "opacity(0.5) invert(1)" })}
        </Row>
      </Window>,
      { width: 320, height: 60 },
    );
    const at = (index: number, x = 30, y = 30) => pixel(image, index * 40 + x, y);
    const near = (got: number[], want: number[]) => expect({ got, want, close: got.every((value, i) => Math.abs(value - want[i]!) <= 2) }).toMatchObject({ close: true });
    near(at(0), [96, 96, 96]);
    near(at(1), [233, 92, 181]);
    near(at(2), [255, 255, 239]);
    near(at(3), [0, 109, 109]);
    near(at(4), [128, 255, 255]);
    near(at(5), [0, 128, 128]);
    near(at(6), [0, 0, 0]);
    near(at(6, 10, 10), [0, 255, 255]);
    near(at(7), [128, 128, 128]);
  });

  test("Markdown is parsed and Code is highlighted, as on the desktop", async () => {
    const renderer = await createHeadlessTestRenderer(() => (
      <Window width={320} height={200}>
        <Markdown id="md" source={"# Title\n\n**Bold** body"} />
      </Window>
    ));
    try {
      const snapshot = await renderer.inspect();
      expect(snapshot.nodes.find((node) => node.id === "md")?.text).toBe("Title\n\nBold body");
    } finally {
      renderer.close();
    }
    // Coloured ink: syntax colours are chromatic; the plain foreground (and its antialiasing) is grey.
    const chromatic = (image: RgbaImage) => {
      let count = 0;
      for (let y = 0; y < image.height; y++) {
        for (let x = 0; x < image.width; x++) {
          const [r, g, b] = pixel(image, x, y);
          if (Math.max(r, g, b) - Math.min(r, g, b) > 80) count++;
        }
      }
      return count;
    };
    const source = "export const answer = 42;";
    const code = await renderToRgba(<Window width={360} height={60} theme={darkTheme}><Code code={source} language="ts" /></Window>);
    const plain = await renderToRgba(<Window width={360} height={60} theme={darkTheme}><Code code={source} language="text" /></Window>);
    expect(chromatic(plain)).toBeLessThan(20);
    expect(chromatic(code)).toBeGreaterThan(100);
  });

  test("time only moves with advanceMotion: transitions are reproducible", async () => {
    let wide = false;
    const app = await createHeadlessApp(() => (
      <Window width={400} height={100}>
        <View
          id="bar"
          style={{ width: wide ? 300 : 100, height: 20, background: "#7c5cff", transition: { width: { duration: 200, easing: "linear" } } }}
        />
      </Window>
    ));
    try {
      wide = true;
      app.update();
      await app.settle();
      const width = async () => (await app.inspect()).nodes.find((node) => node.id === "bar")!.width;
      expect(await width()).toBe(100);
      await app.advanceMotion(100);
      expect(await width()).toBeCloseTo(200, 0);
      await app.advanceMotion(100);
      expect(await width()).toBe(300);
    } finally {
      app.close();
    }
  });

  test("spring, cubic-bezier() and steps() transitions move as their curves say, from styles and Tailwind classes", async () => {
    let wide = false;
    const width = (easing: MotionEasing): Style => ({ width: wide ? 200 : 100, height: 20, transition: { width: { duration: 100, easing } } });
    const app = await createHeadlessApp(() => (
      <Window width={400} height={200}>
        <View id="stepped" style={width("steps(4, jump-end)")} />
        <View id="bezier" style={width("cubic-bezier(0.25, 0.1, 0.25, 1)")} />
        <View id="spring" style={width({ type: "spring", stiffness: 100, damping: 10 })} />
        <View id="tailwind" className={`h-5 transition duration-100 ease-[steps(2,jump-start)] ${wide ? "w-[200px]" : "w-[100px]"}`} />
      </Window>
    ));
    try {
      wide = true;
      app.update();
      await app.settle();
      const widths = async () => Object.fromEntries((await app.inspect()).nodes.map((node) => [node.id, node.width]));
      // A unit-mass oscillator released 100 px short of its target: ω = 10, ζ = 0.5.
      const spring = (ms: number) => {
        const t = ms / 1000, damped = 10 * Math.sqrt(0.75);
        return 200 - 100 * Math.exp(-5 * t) * (Math.cos(damped * t) + (5 / damped) * Math.sin(damped * t));
      };
      await app.advanceMotion(30);
      let now = await widths();
      expect(now.stepped).toBe(125);
      expect(now.tailwind).toBe(150);
      await app.advanceMotion(20);
      now = await widths();
      // CSS `ease` (this curve) is 80.24% of the way at half its duration.
      expect(Math.abs(now.bezier! - 180.24)).toBeLessThanOrEqual(0.5);
      expect(Math.abs(now.spring! - spring(50))).toBeLessThanOrEqual(0.5);
      await app.advanceMotion(49);
      now = await widths();
      expect(now.stepped).toBe(175);
      expect(now.tailwind).toBe(200);
      let peak = 0;
      for (let ms = 99; ms < 700; ms += 16) {
        const current = (await widths()).spring!;
        expect(Math.abs(current - spring(ms))).toBeLessThanOrEqual(0.5);
        peak = Math.max(peak, current);
        await app.advanceMotion(16);
      }
      // ζ = 0.5 overshoots by 16%, and the spring then comes to rest on its target, frames ending.
      expect(peak).toBeGreaterThan(214);
      await app.advanceMotion(3000);
      const settled = await app.inspect();
      expect(settled.nodes.find((node) => node.id === "spring")!.width).toBe(200);
      expect(settled.activeMotions).toBe(0);
    } finally {
      app.close();
    }
  });

  test("a layout node slides to its new box on a spring, painted and hit where it is", async () => {
    let inserted = false;
    const clicks: string[] = [];
    const spring = { type: "spring", stiffness: 300, damping: 20 } as const;
    const item = (id: string, height: number) => (
      <Pressable key={id} id={id} layout onClick={() => clicks.push(id)}
        style={{ width: 100, height, background: id === "card" ? "#ff0000" : "#0000ff", transition: { layout: { easing: spring } } }} />
    );
    const app = await createHeadlessApp(() => (
      <Window width={200} height={200} style={{ background: "#ffffff" }}>
        <Column>{inserted ? [item("new", 60), item("card", 40)] : [item("card", 40)]}</Column>
      </Window>
    ));
    try {
      const card = async () => (await app.inspect()).nodes.find((node) => node.id === "card")!;
      const before = await card();
      inserted = true;
      app.update();
      await app.settle();
      // Laid out 60 px lower at once, painted where it was.
      expect((await card()).y).toBe(before.y + 60);
      expect((await card()).animatedBox).toEqual({ x: before.x, y: before.y, width: 100, height: 40 });
      // ω = √300, ζ = 20 / (2√300): the oscillator released 60 px above its box.
      const y = (ms: number) => {
        const t = ms / 1000, omega = Math.sqrt(300), zeta = 20 / (2 * omega), damped = omega * Math.sqrt(1 - zeta * zeta);
        return before.y + 60 - 60 * Math.exp(-zeta * omega * t) * (Math.cos(damped * t) + ((zeta * omega) / damped) * Math.sin(damped * t));
      };
      await app.advanceMotion(40);
      const at40 = (await card()).animatedBox!;
      expect(at40.y).toBeCloseTo(y(40), 2);
      // The pixels move with it: red where it paints, the window where only its layout box is.
      const image = app.pixels();
      expect(pixel(image, before.x + 50, at40.y + 2)).toEqual([255, 0, 0]);
      expect(pixel(image, before.x + 50, before.y + 98)).toEqual([255, 255, 255]);
      // A press where it paints is on it.
      app.debug({ type: "input", action: "move", x: before.x + 50, y: at40.y + 5 });
      app.debug({ type: "input", action: "down" });
      app.debug({ type: "input", action: "up" });
      await app.settle();
      expect(clicks).toEqual(["card"]);
      for (let ms = 56; ms < 400; ms += 16) {
        await app.advanceMotion(16);
        expect((await card()).animatedBox?.y ?? before.y + 60).toBeCloseTo(y(ms), 2);
      }
      await app.advanceMotion(2000);
      const settled = await app.inspect();
      expect(settled.nodes.find((node) => node.id === "card")!.animatedBox).toBeUndefined();
      expect(settled.activeMotions).toBe(0);
    } finally {
      app.close();
    }
  });

  test("a canvas keeps what each frame drew on its bitmap, and getImageData reads it back", async () => {
    const app = await createHeadlessApp(() => (
      <Window width={40} height={20} style={{ background: "#ffffff" }}>
        <canvas id="c" width={20} height={10} style={{ width: 40, height: 20 }} />
      </Window>
    ));
    try {
      const ctx = app.canvas("c").getContext("2d");
      ctx.fillStyle = "#ff0000";
      ctx.fillRect(0, 0, 10, 10);
      // A later list adds to the bitmap: the red stays.
      expect([...ctx.getImageData(5, 5, 1, 1).data]).toEqual([255, 0, 0, 255]);
      ctx.fillStyle = "rgba(0, 0, 255, 0.5)";
      ctx.fillRect(10, 0, 10, 10);
      ctx.clearRect(0, 0, 2, 2);
      const read = ctx.getImageData(0, 0, 20, 10).data;
      const at = (x: number, y: number) => [...read.subarray((y * 20 + x) * 4, (y * 20 + x) * 4 + 4)];
      expect(at(5, 5)).toEqual([255, 0, 0, 255]);
      expect(at(1, 1)).toEqual([0, 0, 0, 0]);
      expect(at(15, 5)[2]).toBeGreaterThanOrEqual(253);
      expect(Math.abs(at(15, 5)[3]! - 128)).toBeLessThanOrEqual(1);
      // The window shows the 20×10 bitmap over the 40×20 box.
      await app.settle();
      const image = app.pixels();
      const shown = (x: number, y: number) => [...image.rgba.subarray((y * image.width + x) * 4, (y * image.width + x) * 4 + 3)];
      expect(shown(10, 10)).toEqual([255, 0, 0]);
      expect(shown(30, 10)[0]).toBeLessThan(140);
    } finally {
      app.close();
    }
  });

  test("an OffscreenCanvas draws on this runtime, and a canvas draws its pixels as they were when drawImage took them", async () => {
    const app = await createHeadlessApp(() => (
      <Window width={20} height={10} style={{ background: "#ffffff" }}>
        <canvas id="c" width={20} height={10} />
      </Window>
    ));
    try {
      const sprite = new OffscreenCanvas(10, 10);
      const s = sprite.getContext("2d");
      s.fillStyle = "#00ff00";
      s.fillRect(0, 0, 10, 10);
      const ctx = app.canvas("c").getContext("2d");
      ctx.drawImage(sprite, 10, 0);
      s.fillStyle = "#ff0000";
      s.fillRect(0, 0, 10, 10);
      expect([...s.getImageData(5, 5, 1, 1).data]).toEqual([255, 0, 0, 255]);
      expect([...ctx.getImageData(15, 5, 1, 1).data]).toEqual([0, 255, 0, 255]);
      expect([...ctx.getImageData(5, 5, 1, 1).data]).toEqual([0, 0, 0, 0]);
    } finally {
      app.close();
    }
  });

  test("toDataURL, convertToBlob and createImageBitmap encode, decode and scale pixels on this runtime", async () => {
    const app = await createHeadlessApp(() => (
      <Window width={20} height={10} style={{ background: "#ffffff" }}>
        <canvas id="c" width={4} height={2} />
      </Window>
    ));
    const directory = mkdtempSync(join(tmpdir(), "tarve-headless-files-"));
    try {
      const canvas = app.canvas("c"), ctx = canvas.getContext("2d");
      ctx.fillStyle = "#ff0000";
      ctx.fillRect(0, 0, 2, 2);
      ctx.fillStyle = "rgba(0, 0, 255, 0.5)";
      ctx.fillRect(2, 0, 1, 2);
      const url = canvas.toDataURL();
      expect(url.slice(0, 22)).toBe("data:image/png;base64,");
      writeFileSync(join(directory, "c.png"), Buffer.from(url.slice(22), "base64"));
      const png = await readPngRgba(join(directory, "c.png"));
      expect([png.width, png.height, [...png.rgba]]).toEqual([4, 2, [...ctx.getImageData(0, 0, 4, 2).data]]);
      const sprite = new OffscreenCanvas(2, 1);
      sprite.getContext("2d").fillRect(0, 0, 1, 1);
      const webp = await sprite.convertToBlob({ type: "image/webp" });
      expect(webp.type).toBe("image/webp");
      const bitmap = await createImageBitmap(webp, { resizeWidth: 4, resizeHeight: 1, resizeQuality: "pixelated" });
      const check = new OffscreenCanvas(4, 1), c = check.getContext("2d");
      c.drawImage(bitmap, 0, 0);
      expect([...c.getImageData(0, 0, 4, 1).data]).toEqual([0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0]);
    } finally {
      app.close();
      rmSync(directory, { recursive: true, force: true });
    }
  });

  test("spin rotates on the motion clock", async () => {
    const app = await createHeadlessApp(() => (
      <Window width={80} height={80}>
        <Column flex={1} align="center" justify="center">
          <Spinner size={48} />
        </Column>
      </Window>
    ));
    try {
      const before = app.png();
      expect(Buffer.from(app.png()).equals(Buffer.from(before))).toBe(true);
      await app.advanceMotion(200);
      expect(Buffer.from(app.png()).equals(Buffer.from(before))).toBe(false);
    } finally {
      app.close();
    }
  });

  test("a stepped clock runs requestAnimationFrame callbacks once per advanceMotion, at the clock's time", async () => {
    const times: number[] = [];
    const width = signal(0);
    const app = await createHeadlessApp(() => (
      <Window width={100} height={20} style={{ background: "#000000" }}>
        <View style={{ width, height: 20, background: "#ffffff" }} />
      </Window>
    ), { clock: "stepped" });
    try {
      const tick = (time: number) => {
        times.push(time);
        width.value = time / 10;
        app.requestAnimationFrame(tick);
      };
      app.requestAnimationFrame(tick);
      await app.settle();
      expect(times).toEqual([]);
      await app.advanceMotion(0);
      await app.advanceMotion(250);
      const painted = (await app.inspect()).frames;
      await app.advanceMotion(250.5);
      await app.settle();
      expect(times).toEqual([0, 250, 500.5]);
      // The callbacks ran before the step's paint: one paint draws what they changed.
      expect((await app.inspect()).frames).toBe(painted + 1);
      // 50.05 px of white.
      const image = app.pixels();
      expect(pixel(image, 49, 10)).toEqual([255, 255, 255]);
      expect(pixel(image, 51, 10)).toEqual([0, 0, 0]);
    } finally {
      app.close();
    }
  });

  test("a realtime app's fps falls to zero once it has been idle for a second", async () => {
    const clock = installClock();
    const app = await createHeadlessApp(
      () => (
        <Window width={80} height={40}>
          <Text>idle</Text>
        </Window>
      ),
      { clock: "realtime" },
    );
    try {
      await app.settle();
      await clock.advance(999);
      expect((await app.inspect()).fps).toBeGreaterThan(0);
      await clock.advance(101);
      expect((await app.inspect()).fps).toBe(0);
    } finally {
      app.close();
      clock.uninstall();
    }
  });

  test("a signal in a composed button's or a legend's label renames it in the native tree", async () => {
    const errors: string[] = [];
    const count = signal(1);
    const app = await createHeadlessApp(
      () => (
        <Window width={200} height={160}>
          <Button id="clicks"><Text>Clicks</Text>{count}</Button>
          <fieldset><legend>Step {count}</legend><p>x</p></fieldset>
        </Window>
      ),
      { onError: (event) => errors.push(event.error.message) },
    );
    try {
      await app.settle();
      count.value = 2;
      await app.settle();
      const labels = (await app.inspect()).nodes.flatMap((node) => (node.control?.label ? [node.control.label] : []));
      expect(labels).toEqual(["Clicks 2", "Step 2"]);
      expect(errors).toEqual([]);
    } finally {
      app.close();
    }
  });

  test("a signal inside phrasing elements renders and updates its text in the native tree", async () => {
    const errors: string[] = [];
    const count = signal(1);
    let renders = 0;
    const app = await createHeadlessApp(
      () => {
        renders++;
        return (
          <Window width={240} height={160}>
            <p id="span">Total <span>{count}</span></p>
            <p id="link"><a href="https://example.com">{count}</a> items</p>
            <Text id="text">Total {count} <strong>now</strong></Text>
          </Window>
        );
      },
      { onError: (event) => errors.push(event.error.message) },
    );
    const texts = async () => {
      const nodes = (await app.inspect()).nodes;
      return ["span", "link", "text"].map((id) => nodes.find((node) => node.id === id)?.text);
    };
    try {
      await app.settle();
      expect(await texts()).toEqual(["Total 1", "1 items", "Total 1 now"]);
      // Longer, then shorter: the runs after the signal move with its text.
      for (const [value, expected] of [[12345, ["Total 12345", "12345 items", "Total 12345 now"]], [7, ["Total 7", "7 items", "Total 7 now"]]] as const) {
        count.value = value;
        await app.settle();
        expect(await texts()).toEqual([...expected]);
      }
      expect(renders).toBe(1);
      expect(errors).toEqual([]);
    } finally {
      app.close();
    }
  });

  test("a text of strings and signals collapses white space and transforms case on every update", async () => {
    const name = signal("ada  lovelace");
    const app = await createHeadlessApp(() => (
      <Window width={240} height={120}>
        <p id="upper" style={{ textTransform: "uppercase" }}>Hi {name}</p>
        <p id="plain">Hi {name}</p>
      </Window>
    ));
    const texts = async () => {
      const nodes = (await app.inspect()).nodes;
      return ["upper", "plain"].map((id) => nodes.find((node) => node.id === id)?.text);
    };
    try {
      await app.settle();
      expect(await texts()).toEqual(["HI ADA LOVELACE", "Hi ada lovelace"]);
      name.value = "bob \n smith ";
      await app.settle();
      expect(await texts()).toEqual(["HI BOB SMITH", "Hi bob smith"]);
    } finally {
      app.close();
    }
  });

  test("a signal in bold text keeps following its paragraph's colour signal", async () => {
    const tone = signal("#ff0000");
    const count = signal("WWW");
    const app = await createHeadlessApp(() => (
      <Window width={240} height={80}>
        <Text style={{ color: tone, fontSize: 32 }}>T <strong>{count}</strong></Text>
      </Window>
    ));
    const shades = () => {
      const { rgba: data } = app.pixels();
      let red = 0, green = 0;
      for (let i = 0; i < data.length; i += 4) {
        if (data[i]! > 160 && data[i + 1]! < 90) red++;
        else if (data[i + 1]! > 160 && data[i]! < 90) green++;
      }
      return { red, green };
    };
    try {
      await app.settle();
      expect(shades().red).toBeGreaterThan(0);
      tone.value = "#00ff00";
      await app.settle();
      count.value = "MMM";
      await app.settle();
      const after = shades();
      expect(after.green).toBeGreaterThan(0);
      expect(after.red).toBe(0);
    } finally {
      app.close();
    }
  });

  test("a signal beside phrasing elements in li, dt and dd shares their line", async () => {
    const errors: string[] = [];
    const count = signal(1);
    const app = await createHeadlessApp(
      () => (
        <Window width={240} height={200}>
          <ul><li>Count <strong>x</strong> {count}</li></ul>
          <dl><dt>Term <em>e</em> {count}</dt><dd>Def <code>c</code> {count}</dd></dl>
        </Window>
      ),
      { onError: (event) => errors.push(event.error.message) },
    );
    const texts = async () => (await app.inspect()).nodes.filter((node) => node.kind === "text").map((node) => node.text);
    try {
      await app.settle();
      expect(await texts()).toEqual(["•", "Count x 1", "Term e 1", "Def c 1"]);
      count.value = 2;
      await app.settle();
      expect(await texts()).toEqual(["•", "Count x 2", "Term e 2", "Def c 2"]);
      expect(errors).toEqual([]);
    } finally {
      app.close();
    }
  });

  test("an empty signal caption or summary names its control Table or Details", async () => {
    const errors: string[] = [];
    const title = signal("");
    const app = await createHeadlessApp(
      () => (
        <Window width={240} height={200}>
          <table id="grid"><caption>{title}</caption><tbody><tr><td>a</td></tr></tbody></table>
          <details id="more"><summary>{title}</summary><p>x</p></details>
        </Window>
      ),
      { onError: (event) => errors.push(event.error.message) },
    );
    const labels = async () => {
      const nodes = (await app.inspect()).nodes;
      return ["grid", "more-summary"].map((id) => nodes.find((node) => node.id === id)?.control?.label);
    };
    try {
      await app.settle();
      expect(await labels()).toEqual(["Table", "Details"]);
      title.value = "Intro";
      await app.settle();
      expect(await labels()).toEqual(["Intro", "Intro"]);
      title.value = "";
      await app.settle();
      expect(await labels()).toEqual(["Table", "Details"]);
      expect(errors).toEqual([]);
    } finally {
      app.close();
    }
  });

  test("a label of text and a signal shows and is named by the signal's value in the native tree", async () => {
    const errors: string[] = [];
    const count = signal(1);
    let renders = 0;
    const app = await createHeadlessApp(
      () => {
        renders++;
        return (
          <Window width={240} height={120}>
            <label id="name-label" htmlFor="name">Name {count}</label>
            <input id="name" />
          </Window>
        );
      },
      { onError: (event) => errors.push(event.error.message) },
    );
    const read = async () => {
      const nodes = (await app.inspect()).nodes;
      return [nodes.find((node) => node.id === "name-label")?.control?.label, nodes.filter((node) => node.kind === "text").map((node) => node.text)];
    };
    try {
      await app.settle();
      expect(await read()).toEqual(["Name 1", ["Name 1"]]);
      count.value = 22;
      await app.settle();
      expect(await read()).toEqual(["Name 22", ["Name 22"]]);
      expect(renders).toBe(1);
      expect(errors).toEqual([]);
    } finally {
      app.close();
    }
  });

  test("text and a signal directly in a table, row group or row render as one text before the table", async () => {
    const errors: string[] = [];
    const count = signal(1);
    const app = await createHeadlessApp(
      () => (
        <Window width={240} height={160}>
          <table id="grid">Total: <tbody>{count}<tr> rows<td>a</td>{" "}<td>b</td></tr></tbody></table>
        </Window>
      ),
      { onError: (event) => errors.push(event.error.message) },
    );
    const read = async () => {
      const nodes = (await app.inspect()).nodes;
      const texts = nodes.filter((node) => node.kind === "text");
      const grid = nodes.find((node) => node.id === "grid")!;
      return { texts: texts.map((node) => node.text), above: texts[0]!.y + texts[0]!.height <= grid.y };
    };
    try {
      await app.settle();
      // The HTML parser moves each run holding more than white space before the table, into one text node.
      expect(await read()).toEqual({ texts: ["Total: 1 rows", "a", "b"], above: true });
      count.value = 22;
      await app.settle();
      expect(await read()).toEqual({ texts: ["Total: 22 rows", "a", "b"], above: true });
      expect(errors).toEqual([]);
    } finally {
      app.close();
    }
  });

  describe("activating a label activates its control", () => {
    type App = Awaited<ReturnType<typeof createHeadlessApp>>;
    const clickAt = async (app: App, x: number, y: number) => {
      app.debug({ type: "input", action: "move", x, y });
      app.debug({ type: "input", action: "down" });
      app.debug({ type: "input", action: "up" });
      await app.settle();
    };
    const box = async (app: App, id: string) => (await app.inspect()).nodes.find((node) => node.id === id)!;
    const clickCentre = async (app: App, id: string) => {
      const node = await box(app, id);
      await clickAt(app, node.x + node.width / 2, node.y + node.height / 2);
    };

    test("a block label with htmlFor focuses its input; one for a disabled input does nothing", async () => {
      const errors: string[] = [];
      const app = await createHeadlessApp(
        () => (
          <Window width={240} height={200}>
            <label id="name-label" htmlFor="name">Name</label>
            <input id="name" />
            <label id="locked-label" htmlFor="locked">Locked</label>
            <input id="locked" disabled />
          </Window>
        ),
        { onError: (event) => errors.push(event.error.message) },
      );
      try {
        await app.settle();
        await clickCentre(app, "locked-label");
        expect((await app.inspect()).focused).toBeNull();
        await clickCentre(app, "name-label");
        expect((await app.inspect()).focused).toBe("name");
        expect(errors).toEqual([]);
      } finally {
        app.close();
      }
    });

    test("a label run inside a paragraph toggles its checkbox", async () => {
      const errors: string[] = [];
      const changes: boolean[] = [];
      const app = await createHeadlessApp(
        () => (
          <Window width={320} height={160}>
            <p id="terms"><label htmlFor="agree">I agree</label> to the terms and conditions</p>
            <input id="agree" type="checkbox" onCheckedChange={(next) => changes.push(next)} />
          </Window>
        ),
        { onError: (event) => errors.push(event.error.message) },
      );
      try {
        await app.settle();
        const terms = await box(app, "terms");
        // The paragraph starts with the label's text.
        await clickAt(app, terms.x + 4, terms.y + terms.height / 2);
        expect(changes).toEqual([true]);
        expect((await box(app, "agree")).control?.checked).toBe(true);
        expect(errors).toEqual([]);
      } finally {
        app.close();
      }
    });

    test("a click on a control inside its label toggles it once; a click on the label's text toggles it", async () => {
      const errors: string[] = [];
      const changes: boolean[] = [];
      const app = await createHeadlessApp(
        () => (
          <Window width={320} height={160}>
            <label id="news"><input id="news-box" type="checkbox" onCheckedChange={(next) => changes.push(next)} /> Subscribe</label>
          </Window>
        ),
        { onError: (event) => errors.push(event.error.message) },
      );
      try {
        await app.settle();
        const control = await box(app, "news-box");
        await clickAt(app, control.x + 9, control.y + control.height / 2);
        expect(changes).toEqual([true]);
        // The checkbox lies in the label's line, before its text.
        const text = (await app.inspect()).nodes.find((node) => node.kind === "text" && node.text?.endsWith(" Subscribe"))!;
        expect(control.x).toBeGreaterThanOrEqual(text.x);
        expect(control.y).toBeGreaterThanOrEqual(text.y);
        expect(control.y + control.height).toBeLessThanOrEqual(text.y + text.height);
        await clickAt(app, text.x + text.width - 8, text.y + text.height / 2);
        expect(changes).toEqual([true, false]);
        expect((await box(app, "news-box")).control?.checked).toBe(false);
        expect(errors).toEqual([]);
      } finally {
        app.close();
      }
    });

    test("a label holding a checkbox inside a paragraph lies in its line and toggles it once", async () => {
      const errors: string[] = [];
      const changes: boolean[] = [];
      const app = await createHeadlessApp(
        () => (
          <Window width={400} height={160}>
            <p id="terms">Please <label>accept <input id="ok" type="checkbox" onCheckedChange={(next) => changes.push(next)} /></label> the terms</p>
          </Window>
        ),
        { onError: (event) => errors.push(event.error.message) },
      );
      try {
        await app.settle();
        const terms = await box(app, "terms");
        const control = await box(app, "ok");
        // After "Please accept", inside the paragraph's one line.
        expect(control.x).toBeGreaterThan(terms.x + 60);
        expect(control.y).toBeGreaterThanOrEqual(terms.y);
        expect(control.y + control.height).toBeLessThanOrEqual(terms.y + terms.height);
        await clickCentre(app, "ok");
        expect(changes).toEqual([true]);
        // "accept", just before the checkbox: the label's text.
        await clickAt(app, control.x - 12, control.y + control.height / 2);
        expect(changes).toEqual([true, false]);
        expect(errors).toEqual([]);
      } finally {
        app.close();
      }
    });

    test("labels of range, date, color and file inputs activate them as their own click does", async () => {
      const errors: string[] = [];
      const files: string[][] = [];
      const dialogs: string[] = [];
      const app = await createHeadlessApp(
        () => (
          <Window width={400} height={420}>
            <label id="vol-label" htmlFor="vol">Volume</label>
            <input id="vol" type="range" />
            <label id="day-label" htmlFor="day">Day</label>
            <input id="day" type="date" />
            <label id="tint-label" htmlFor="tint">Tint</label>
            <input id="tint" type="color" />
            <label id="doc-label" htmlFor="doc">Document</label>
            <input id="doc" type="file" onFiles={(paths) => files.push(paths)} />
          </Window>
        ),
        { onError: (event) => errors.push(event.error.message) },
      );
      // The user picks a file in the dialog the app asks for.
      const send = app.bridge.send.bind(app.bridge);
      app.bridge.send = (command) => {
        if (command.type !== "fileDialog") return send(command);
        dialogs.push(command.mode);
        queueMicrotask(() => app.bridge.emit({ type: "fileDialog", requestId: command.requestId, paths: ["C:/docs/a.txt"] }));
      };
      try {
        await app.settle();
        await clickCentre(app, "vol-label");
        expect((await app.inspect()).focused).toBe("vol");
        await clickCentre(app, "day-label");
        expect((await app.inspect()).focused).toBe("day-trigger");
        await clickCentre(app, "tint-label");
        expect((await box(app, "tint-swatch")).control?.expanded).toBe(true);
        await clickCentre(app, "doc-label");
        await app.settle();
        expect(dialogs).toEqual(["openFile"]);
        expect(files).toEqual([["C:/docs/a.txt"]]);
        expect((await box(app, "doc-name")).text).toBe("a.txt");
        expect(errors).toEqual([]);
      } finally {
        app.close();
      }
    });

    test("a label clicks any button it names, and memo rows of buttons with ids are reused", async () => {
      const errors: string[] = [];
      const clicked: number[] = [];
      const renders = [0, 0, 0, 0];
      const Item = memo((props: { index: number }) => {
        renders[props.index]!++;
        return <div><button id={`b${props.index}`} onClick={() => clicked.push(props.index)}>Item {props.index}</button></div>;
      });
      let tick = 0;
      const app = await createHeadlessApp(
        () => (
          <Window width={320} height={240}>
            <p>Tick {tick}</p>
            <label id="press" htmlFor="b1">Press</label>
            {[0, 1, 2, 3].map((index) => <Item key={index} index={index} />)}
          </Window>
        ),
        { onError: (event) => errors.push(event.error.message) },
      );
      try {
        await app.settle();
        await clickCentre(app, "press");
        expect(clicked).toEqual([1]);
        const before = renders.slice();
        tick++;
        app.update();
        await app.settle();
        // Only the labelled button's row compiles again; the others keep their memo.
        expect([renders[0], renders[2], renders[3]]).toEqual([before[0], before[2], before[3]]);
        await clickCentre(app, "press");
        expect(clicked).toEqual([1, 1]);
        expect(errors).toEqual([]);
      } finally {
        app.close();
      }
    });
  });

  test("the file services answer at once that headless has none, instead of waiting for an answer", async () => {
    const app = await createHeadlessApp(() => <Window width={100} height={100} />);
    try {
      expect(await app.showInFolder("a.txt")).toEqual({ supported: false, error: "showInFolder is not available headless" });
      expect(await app.moveToTrash("a.txt")).toEqual({ supported: false, error: "moveToTrash is not available headless" });
      expect(await app.fileIcon({ extension: "pdf" })).toEqual({ supported: false, error: "fileIcon is not available headless" });
      expect(await app.standardDirectories()).toEqual({ supported: false, error: "standardDirectories is not available headless" });
    } finally {
      app.close();
    }
  });

  test("form controls inside a paragraph lie in its lines, wrap with them and take focus and clicks", async () => {
    const errors: string[] = [];
    let clicks = 0;
    const app = await createHeadlessApp(
      () => (
        <Window width={420} height={360}>
          <p id="wide" style={{ width: 400 }}>Name <input id="name" style={{ width: 100 }} /> then <button id="go" onClick={() => clicks++}>Go</button> end</p>
          <p id="narrow" style={{ width: 120 }}>Name <input id="name2" style={{ width: 100 }} /> then <button id="go2">Go</button> end</p>
          <p id="more" style={{ width: 400 }}>Pick <select id="pick"><option value="a">A</option></select> or <textarea id="note" style={{ width: 80, height: 40 }} /></p>
        </Window>
      ),
      { onError: (event) => errors.push(event.error.message) },
    );
    try {
      await app.settle();
      const nodes = (await app.inspect()).nodes;
      const at = (id: string) => nodes.find((node) => node.id === id)!;
      const inside = (id: string, text: string) => {
        const [node, line] = [at(id), at(text)];
        return node.x >= line.x && node.y >= line.y && node.x + node.width <= line.x + line.width && node.y + node.height <= line.y + line.height;
      };
      const [wide, name, go] = [at("wide"), at("name"), at("go")];
      // One line: "Name", the field, "then", the button, "end".
      expect(inside("name", "wide") && inside("go", "wide")).toBe(true);
      expect(name.x).toBeGreaterThan(wide.x + 20);
      expect(go.x).toBeGreaterThan(name.x + name.width + 20);
      expect(go.y < name.y + name.height && name.y < go.y + go.height).toBe(true);
      // Too narrow for "Name" and the field: the field starts the next line, the button one after it.
      const [narrow, name2, go2] = [at("narrow"), at("name2"), at("go2")];
      expect(inside("name2", "narrow") && inside("go2", "narrow")).toBe(true);
      expect(Math.abs(name2.x - narrow.x)).toBeLessThan(1);
      expect(name2.y).toBeGreaterThan(narrow.y);
      expect(go2.y).toBeGreaterThanOrEqual(name2.y + name2.height);
      expect(inside("pick-trigger", "more") && inside("note", "more")).toBe(true);
      const click = async (id: string) => {
        const node = at(id);
        app.debug({ type: "input", action: "move", x: node.x + node.width / 2, y: node.y + node.height / 2 });
        app.debug({ type: "input", action: "down" });
        app.debug({ type: "input", action: "up" });
        await app.settle();
      };
      await click("name");
      expect((await app.inspect()).focused).toBe("name");
      await click("go");
      expect(clicks).toBe(1);
      expect(errors).toEqual([]);
    } finally {
      app.close();
    }
  });

  test("a table's text run whose signal is empty takes no space before the table", async () => {
    const errors: string[] = [];
    const count = signal("");
    const app = await createHeadlessApp(
      () => (
        <Window width={240} height={160}>
          <div id="box"><table id="grid">{count}<tr><td>a</td></tr></table></div>
        </Window>
      ),
      { onError: (event) => errors.push(event.error.message) },
    );
    const offset = async () => {
      const nodes = (await app.inspect()).nodes;
      const top = (id: string) => nodes.find((node) => node.id === id)!.y;
      return top("grid") - top("box");
    };
    try {
      await app.settle();
      expect(await offset()).toBe(0);
      count.value = "x";
      await app.settle();
      expect(await offset()).toBeGreaterThan(0);
      count.value = "";
      await app.settle();
      expect(await offset()).toBe(0);
      expect(errors).toEqual([]);
    } finally {
      app.close();
    }
  });

  test("Image files are read from disk and inlined into the tree", async () => {
    const errors: string[] = [];
    const app = await createHeadlessApp(
      () => (
        <Window width={200} height={120}>
          <Image src={join(snapshots, "settings-card.png")} width={200} height={120} fit="cover" />
        </Window>
      ),
      { onError: (event) => errors.push(event.error.message) },
    );
    try {
      expect(errors).toEqual([]);
      expect(inkWithin(app.pixels(), 0, 0, 200, 120)).toBeGreaterThan(1000);
    } finally {
      app.close();
    }
  });

  test("an image's onLoad arrives with the frame that drew it", async () => {
    const file = join(snapshots, "settings-card.png");
    const header = readFileSync(file);
    const natural = `${header.readUInt32BE(16)}x${header.readUInt32BE(20)}`;
    const loads: string[] = [];
    let shown = false;
    const app = await createHeadlessApp(() => (
      <Window width={200} height={120}>
        {shown ? <Image src={file} width={200} height={120} onLoad={event => loads.push(`${event.width}x${event.height}`)} /> : null}
      </Window>
    ));
    try {
      shown = true;
      app.update();
      app.flush();
      // One frame: it lays the image out, draws it and hands over what that frame reported.
      app.pixels();
      expect(loads).toEqual([natural]);
    } finally {
      app.close();
    }
  });

  test("an animated GIF plays its frames on the motion clock, and paused holds one", async () => {
    // 1x1, red then green for 100 ms each, looping: one LZW code per frame.
    const frame = (code: number) => [0x21, 0xf9, 4, 0, 10, 0, 0, 0, 0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, code, 1, 0];
    const gif = Uint8Array.from([
      ...Buffer.from("GIF89a"), 1, 0, 1, 0, 0x80, 0, 0, 255, 0, 0, 0, 255, 0,
      0x21, 0xff, 11, ...Buffer.from("NETSCAPE2.0"), 3, 1, 0, 0, 0,
      ...frame(0x44), ...frame(0x4c), 0x3b,
    ]);
    const state = store({ paused: false });
    const app = await createHeadlessApp(() => (
      <Window width={40} height={40}>
        <Image src={gif} paused={state.paused} width={40} height={40} />
      </Window>
    ));
    const shown = () => pixel(app.pixels(), 20, 20);
    try {
      expect(shown()).toEqual([255, 0, 0]);
      await app.advanceMotion(100);
      expect(shown()).toEqual([0, 255, 0]);
      await app.advanceMotion(100);
      expect(shown()).toEqual([255, 0, 0]);
      state.paused = true;
      await app.settle();
      await app.advanceMotion(500);
      expect(shown()).toEqual([255, 0, 0]);
      state.paused = false;
      await app.settle();
      await app.advanceMotion(100);
      expect(shown()).toEqual([0, 255, 0]);
    } finally {
      app.close();
    }
  });

  test("a stepped clock slower than an animated GIF shows the frame due at each step: frame 50 of a 50 fps GIF at 1 s", async () => {
    // 1x1, 60 frames of 20 ms, frame i in colour i of a 64-colour table, looping. Each frame's
    // pixels are three 7-bit LZW codes: clear (64), the colour, end (65).
    const colours = Array.from({ length: 64 }, (_, index) => [index * 4, 0, 255 - index * 4]);
    const frame = (index: number) => {
      const codes = 64 | index << 7 | 65 << 14;
      return [0x21, 0xf9, 4, 0, 2, 0, 0, 0, 0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 6, 3, codes & 0xff, codes >> 8 & 0xff, codes >> 16, 0];
    };
    const gif = Uint8Array.from([
      ...Buffer.from("GIF89a"), 1, 0, 1, 0, 0x85, 0, 0, ...colours.flat(),
      0x21, 0xff, 11, ...Buffer.from("NETSCAPE2.0"), 3, 1, 0, 0, 0,
      ...Array.from({ length: 60 }, (_, index) => frame(index)).flat(), 0x3b,
    ]);
    const app = await createHeadlessApp(() => (
      <Window width={20} height={20}>
        <Image src={gif} width={20} height={20} />
      </Window>
    ), { clock: "stepped" });
    try {
      expect(pixel(app.pixels(), 10, 10)).toEqual([0, 0, 255]);
      // As a 30 fps video steps: each step lands on its frame's time exactly.
      let clock = 0;
      for (let step = 1; step <= 30; step++) {
        const at = step * 1000 / 30;
        await app.advanceMotion(at - clock);
        clock += at - clock;
        expect([at, ...pixel(app.pixels(), 10, 10)]).toEqual([at, ...colours[Math.floor(at / 20) % 60]!]);
      }
      expect(pixel(app.pixels(), 10, 10)).toEqual([200, 0, 55]);
    } finally {
      app.close();
    }
  });

  test("SVG text draws in the bundled fonts, and SVG follows the window's scheme and the node's colour", async () => {
    const schemed = new TextEncoder().encode(`<svg xmlns="http://www.w3.org/2000/svg" width="60" height="20"><style>
      rect { fill: #ff0000 } @media (prefers-color-scheme: dark) { rect { fill: #0000ff } }
    </style><rect width="20" height="20"/><circle cx="50" cy="10" r="8" fill="currentColor"/></svg>`);
    let selected = lightTheme;
    let colour = "#00c800";
    const app = await createHeadlessApp(() => (
      <Window width={200} height={110} theme={selected} style={{ background: "#ffffff" }}>
        <Column padding={10} gap={10}>
          <Svg width={120} height={60} viewBox="0 0 120 60" fill="#000000" stroke="none">
            <text x={0} y={22} fontFamily="monospace" fontSize={20}>iiii</text>
            <text x={0} y={52} fontSize={20}>iiii</text>
          </Svg>
          <View style={{ foreground: colour }}>
            <Image src={{ bytes: schemed, mediaType: "image/svg+xml" }} width={60} height={20} />
          </View>
        </Column>
      </Window>
    ));
    const rightmostInk = (y0: number, y1: number) => {
      const image = app.pixels();
      let right = -1;
      for (let y = y0; y < y1; y++) for (let x = 0; x < image.width; x++) if (pixel(image, x, y)[0] < 128) right = Math.max(right, x);
      return right;
    };
    try {
      await app.settle();
      const mono = rightmostInk(10, 40);
      const sans = rightmostInk(40, 70);
      // JetBrains Mono's "i" is 0.6em wide, Inter's about a quarter of that.
      expect(mono).toBeGreaterThan(50);
      expect(sans).toBeGreaterThan(10);
      expect(sans).toBeLessThan(40);
      expect(pixel(app.pixels(), 20, 90)).toEqual([255, 0, 0]);
      expect(pixel(app.pixels(), 60, 90)).toEqual([0, 200, 0]);
      selected = darkTheme;
      colour = "#ff00ff";
      app.update();
      await app.settle();
      expect(pixel(app.pixels(), 20, 90)).toEqual([0, 0, 255]);
      expect(pixel(app.pixels(), 60, 90)).toEqual([255, 0, 255]);
    } finally {
      app.close();
    }
  });

  test("http(s) Image sources are fetched once painted and laid out with their size", async () => {
    const hits: string[] = [];
    const server = Bun.serve({
      port: 0,
      fetch(request) {
        hits.push(new URL(request.url).pathname);
        return new Response('<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#e11d48"/></svg>', { headers: { "content-type": "image/svg+xml" } });
      },
    });
    const app = await createHeadlessApp(() => (
      <Window width={200} height={120}>
        <Image id="remote" src={`http://127.0.0.1:${server.port}/a.svg`} width={40} />
      </Window>
    ));
    try {
      await app.settle();
      for (let i = 0; i < 100 && !hits.length; i++) await Bun.sleep(10);
      await app.settle();
      expect(hits).toEqual(["/a.svg"]);
      expect((await app.inspect()).nodes.find((node) => node.id === "remote")!.height).toBe(20);
      expect(inkWithin(app.pixels(), 0, 0, 40, 20)).toBeGreaterThan(500);
    } finally {
      app.close();
      server.stop(true);
    }
  });

  test("capture writes a PNG through the AppHandle API", async () => {
    const dir = mkdtempSync(join(tmpdir(), "tarve-headless-"));
    const app = await createHeadlessApp(settingsCard);
    try {
      const path = join(dir, "nested", "capture.png");
      await app.capture(path);
      expect(existsSync(path)).toBe(true);
      const image = await readPngRgba(path);
      expect([image.width, image.height]).toEqual([360, 220]);
    } finally {
      app.close();
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

// Inlining an image's file rewrote the app's compiled node, so every later render saw its `src`
// gone and sent the image again.
test("an image read from a file is sent once, not again on renders that leave it unchanged", async () => {
  let shown = false;
  let count = 0;
  const app = await createHeadlessApp(() => (
    <Window width={200} height={120}>
      <Text id="count">{`n ${count}`}</Text>
      <Column id="host">{shown ? <Column id="box"><Image id="pic" src={join(snapshots, "settings-card.png")} width={20} height={20} /></Column> : null}</Column>
    </Window>
  ));
  const sent: string[] = [];
  const send = app.bridge.send.bind(app.bridge);
  app.bridge.send = (command) => { sent.push(JSON.stringify(command)); send(command); };
  try {
    shown = true;
    app.update();
    await app.settle();
    const sendsOfImage = () => sent.filter((command) => command.includes('"id":"pic"')).length;
    expect(sendsOfImage()).toBe(1);
    for (let render = 0; render < 3; render++) {
      count++;
      app.update();
      await app.settle();
    }
    expect(sendsOfImage()).toBe(1);
  } finally {
    app.close();
  }
});

describe("app lifecycle headless", () => {
  test("keepRunning: closing the window leaves the app running until a quit its handlers allow", async () => {
    const app = await createHeadlessApp(() => <Window width={120} height={60}><Text>tray</Text></Window>, { keepRunning: true });
    const seen: string[] = [];
    app.onLastWindowClosed(() => seen.push("last window closed"));
    let keep = true;
    app.onQuitRequest(request => { seen.push(`quit ${request.reason}`); if (keep) request.preventDefault(); });
    app.close();
    await app.settle();
    expect(seen).toEqual(["last window closed"]);
    expect(app.quit()).toBe(false);
    let closed = false;
    void app.closed.then(() => { closed = true; });
    await app.settle();
    expect(closed).toBe(false);
    keep = false;
    expect(app.quit()).toBe(true);
    await app.closed;
    expect(seen).toEqual(["last window closed", "quit app", "quit app"]);
  });

  test("the session's end waits for the app's handlers, then the app quits", async () => {
    const app = await createHeadlessApp(() => <Window width={120} height={60}><Text>saving</Text></Window>);
    const saved: string[] = [];
    app.onSessionEnd(async ({ reason }) => {
      await Promise.resolve();
      saved.push(reason);
    });
    await app.bridge.endSession("logoff");
    expect(saved).toEqual(["logoff"]);
    await app.closed;
  });

  test("an app closed in the turn it was created leaves core the default environment", async () => {
    await loadHeadlessRuntime();
    const bridge = new HeadlessBridge({ environment: { fontScale: 2, reducedMotion: true, pointer: "coarse" } });
    const app = createApp(() => <Window width={120} height={60}><Text>brief</Text></Window>, { bridge });
    app.close();
    await app.closed;
    expect(viewport()).toMatchObject({ fontScale: 1, reducedMotion: false, pointer: "fine" });
  });
});

test("under reduced motion AnimatePresence removes its child at once", async () => {
  let present = true;
  const app = await createHeadlessApp(() => (
    <Window width={100} height={40}>
      <AnimatePresence id="presence" present={present} exit={{ opacity: 0 }}><View id="box" style={{ width: 20, height: 20 }} /></AnimatePresence>
    </Window>
  ), { environment: { reducedMotion: true } });
  const shown = async () => (await app.inspect()).nodes.some(node => node.id === "box");
  try {
    expect(await shown()).toBe(true);
    present = false;
    app.update();
    await app.settle();
    expect(await shown()).toBe(false);
  } finally {
    app.close();
  }
});

test("headless has no jump list or thumbnail toolbar: answered unsupported, no errors", async () => {
  const app = await createHeadlessApp(() => <Window width={100} height={40}><Text>x</Text></Window>);
  const errors: string[] = [];
  app.onEvent((event) => { if (event.type === "error") errors.push(event.message); });
  try {
    expect(await app.setJumpList({ tasks: [{ title: "New window", args: ["--new"] }] })).toEqual({ supported: false, removed: [] });
    expect(app.setThumbnailButtons([{ id: "play", tooltip: "Play" }])).toEqual({ supported: false });
    await app.settle();
    expect(errors).toEqual([]);
  } finally {
    app.close();
  }
});
