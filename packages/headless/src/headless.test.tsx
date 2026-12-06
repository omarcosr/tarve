import { describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { deflateSync, inflateSync } from "node:zlib";
import { Button, Card, Code, Column, Image, Input, Markdown, Row, Spinner, Text, View, Window, darkTheme, readPngRgba, type RgbaImage } from "@tarve/core";
import { createHeadlessApp, createHeadlessTestRenderer, loadHeadlessRuntime, matchImageSnapshot, renderToPng, renderToRgba } from "./index";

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

  // The website playground runs this build: without the native "markdown" and "syntax"
  // features a Markdown shows its raw source and Code has no highlighting.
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
