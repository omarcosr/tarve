// D3D11 glyph cache under colour glyphs: an emoji no colour page can hold (larger than a page,
// or more emoji than the pages take in one frame) gets a texture of its own. It used to mark
// the whole glyph cache exhausted, and every later frame emptied the coverage pages too,
// dropped the retained spans and rasterized all the text again while the emoji stayed.
import { Column, Row, Text, View, Window, createApp, readPngRgba } from "@tarve/core";
import { strict as assert } from "node:assert";
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

const emoji = Array.from({ length: 80 }, (_, i) => String.fromCodePoint(0x1f600 + i)).join("");
let width = 40;
const errors: string[] = [];
const app = createApp(() => (
  <Window title="Emoji cache smoke" width={720} height={660} resizable={false} style={{ background: "#ffffff" }}>
    <Column padding={8} gap={4}>
      <Text style={{ fontSize: 14, foreground: "#1f2937" }}>The coverage text stays cached: 0123456789 abcdefghijklmnopqrstuvwxyz</Text>
      <Text style={{ fontSize: 20, foreground: "#000000" }}>{emoji}</Text>
      <Row gap={8}>
        <Text style={{ fontSize: 440, foreground: "#000000" }}>😀</Text>
        <View id="bar" style={{ width, height: 12, background: "#2563eb" }} />
      </Row>
    </Column>
  </Window>
), { debug: true, renderer: "gpu", onError: (event: { error: Error }) => errors.push(event.error.message) } as never) as any;

async function stable() {
  let previous = await app.inspect();
  for (let n = 0; n < 3;) {
    await sleep(50);
    const current = await app.inspect();
    n = current.frames > 0 && current.frames === previous.frames ? n + 1 : 0;
    previous = current;
  }
  return previous;
}

try {
  await app.ready;
  const first = await stable();
  if (typeof first.glyphRasterizations !== "number") {
    console.log("[smoke-emoji-cache] SKIP: the renderer counts no glyph rasterizations");
  } else {
    // Frames that only resize a box: no glyph is new, none may be rasterized again.
    for (width = 50; width <= 90; width += 10) {
      app.update();
      await sleep(40);
    }
    const later = await stable();
    assert.ok(later.frames > first.frames, "the box changes presented frames");
    assert.equal(
      later.glyphRasterizations,
      first.glyphRasterizations,
      `redrawing next to an emoji larger than a colour page rasterized ${later.glyphRasterizations - first.glyphRasterizations} glyphs again`,
    );
    mkdirSync(resolve("work"), { recursive: true });
    const path = resolve("work/smoke-emoji-cache.png");
    await app.capture(path);
    const image = await readPngRgba(path);
    let yellow = 0;
    for (let i = 0; i < image.rgba.length; i += 4) {
      if (image.rgba[i]! > 200 && image.rgba[i + 1]! > 150 && image.rgba[i + 2]! < 80) yellow++;
    }
    assert.ok(yellow > 20_000, `the large emoji is drawn in colour (${yellow} yellow pixels)`);
    assert.deepEqual(errors, []);
    console.log(`[smoke-emoji-cache] PASS: ${first.glyphRasterizations} glyph rasterizations, ${yellow} yellow pixels`);
  }
} finally {
  app.close();
  await app.closed;
}
