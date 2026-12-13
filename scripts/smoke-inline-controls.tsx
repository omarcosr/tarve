// Controls inside a paragraph (an input, a button, a select and a checkbox lying in its wrapped
// lines) paint and take clicks where layout puts them on every renderer (CPU, D3D11, Vello), at
// 1x and 1.25x. Each mode's capture is compared with the CPU's at the same scale, and each
// control is clicked through the window's own mouse messages, in device pixels.
// Windows: a scale the display is not at is the window told its monitor went to that DPI
// (WM_DPICHANGED), as Windows tells it on a move to such a monitor; elsewhere only the
// display's scale runs.
//   bun scripts/smoke-inline-controls.tsx        (TARVE_SMOKE_FORCED_WGPU=0 skips forced Vello)
import { strict as assert } from "node:assert";
import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { dlopen, ptr } from "bun:ffi";
import { createApp, readPngRgba, Window } from "@tarve/core";
import { smokeRendererModes } from "./smoke-renderer-modes";

const WIDTH = 360, HEIGHT = 140;
const label = process.env.TARVE_SMOKE_LABEL;
/** 0: the display's. */
const requested = Number(process.env.TARVE_SMOKE_SCALE ?? "0");
const shot = (mode: string, at: number) => resolve(`work/smoke-inline-controls-${mode}-${at}x`);
type Png = Awaited<ReturnType<typeof readPngRgba>>;
type Box = { x: number; y: number; width: number; height: number };
type Layout = { scale: number; boxes: Record<string, Box> };
/** The paragraph and the boxes of its controls (CSS px), by id. */
const BOXES = ["para", "name", "go", "pick-trigger", "agree"] as const;
const CONTROLS = BOXES.slice(1);

if (!label) {
  const script = fileURLToPath(import.meta.url);
  const modes = smokeRendererModes();
  const scales = process.platform === "win32" ? [1, 1.25] : [0];
  for (const at of scales) {
    for (const mode of modes) {
      const env: NodeJS.ProcessEnv = { ...process.env, TARVE_SMOKE_LABEL: mode.label, TARVE_SMOKE_SCALE: String(at), TARVE_RENDERER: mode.renderer };
      if (mode.wgpuBackend) env.WGPU_BACKEND = mode.wgpuBackend;
      else delete env.WGPU_BACKEND;
      const child = spawnSync(process.execPath, [script], { cwd: resolve(import.meta.dirname, ".."), env, stdio: "inherit" });
      assert.equal(child.status, 0, `inline-controls smoke failed on ${mode.label} at ${at}x`);
    }
  }
  // Parity with the CPU's capture but for glyph antialiasing: a pixel differs only when nothing
  // in the other capture's 3x3 neighbourhood matches it, over the window and inside each control.
  const close = (a: Png, i: number, b: Png, j: number) =>
    Math.abs(a.rgba[i]! - b.rgba[j]!) + Math.abs(a.rgba[i + 1]! - b.rgba[j + 1]!) + Math.abs(a.rgba[i + 2]! - b.rgba[j + 2]!) <= 48;
  const unmatched = (a: Png, b: Png, [x0, y0, x1, y1]: number[]) => {
    let count = 0;
    for (let y = y0!; y < y1!; y++) {
      for (let x = x0!; x < x1!; x++) {
        const i = (y * a.width + x) * 4;
        let found = false;
        for (let dy = -1; dy <= 1 && !found; dy++) {
          for (let dx = -1; dx <= 1 && !found; dx++) {
            const nx = x + dx, ny = y + dy;
            if (nx >= 0 && ny >= 0 && nx < b.width && ny < b.height) found = close(a, i, b, (ny * b.width + nx) * 4);
          }
        }
        if (!found) count++;
      }
    }
    return count;
  };
  const percent = (a: Png, b: Png, area: number[]) =>
    (100 * Math.max(unmatched(a, b, area), unmatched(b, a, area))) / ((area[2]! - area[0]!) * (area[3]! - area[1]!));
  const laidOut = (mode: string, at: number) => JSON.parse(readFileSync(`${shot(mode, at)}.json`, "utf8")) as Layout;
  for (const requested of scales) {
    const reference = await readPngRgba(`${shot("cpu", requested)}.png`);
    const { scale: at, boxes } = laidOut("cpu", requested);
    const device = (box: Box) => [Math.floor(box.x * at), Math.floor(box.y * at), Math.ceil((box.x + box.width) * at), Math.ceil((box.y + box.height) * at)];
    for (const mode of modes.filter(mode => mode.label !== "cpu")) {
      const other = await readPngRgba(`${shot(mode.label, requested)}.png`);
      assert.deepEqual(laidOut(mode.label, requested), { scale: at, boxes }, `${mode.label} at ${at}x: layout`);
      assert.equal(other.width, reference.width, `${mode.label} at ${at}x: capture width`);
      assert.equal(other.height, reference.height, `${mode.label} at ${at}x: capture height`);
      const whole = percent(reference, other, [0, 0, reference.width, reference.height]);
      assert.ok(whole < 2, `${mode.label} at ${at}x differs from cpu on ${whole.toFixed(2)}% of pixels`);
      const controls = CONTROLS.map(id => [id, percent(reference, other, device(boxes[id]!))] as const);
      for (const [id, differ] of controls) assert.ok(differ < 10, `${mode.label} at ${at}x: ${id} differs from cpu on ${differ.toFixed(2)}% of its pixels`);
      console.log(`[smoke-inline-controls] ${mode.label} at ${at}x matches cpu: ${whole.toFixed(3)}% of the window, ${controls.map(([id, differ]) => `${id} ${differ.toFixed(2)}%`).join(", ")}`);
    }
  }
  console.log(`[smoke-inline-controls] PASS on ${modes.map(mode => mode.label).join(", ")} at ${scales.join("x, ")}x`);
} else {
  const errors: string[] = [];
  let clicks = 0;
  const checked: boolean[] = [];
  const title = `Inline controls smoke ${label} ${requested}x`;
  const app = createApp(() => (
    <Window title={title} width={WIDTH} height={HEIGHT} resizable={false} style={{ background: "#ffffff" }}>
      <p id="para" style={{ margin: 0, padding: 12, fontSize: 16 }}>Name <input id="name" defaultValue="Ada" style={{ width: 90 }} /> then <button id="go" onClick={() => clicks++}>Go</button>, pick <select id="pick"><option value="a">Alpha</option><option value="b">Beta</option></select> and agree <input id="agree" type="checkbox" onCheckedChange={next => checked.push(next)} /> done.</p>
    </Window>
  ), { debug: true, onError: event => errors.push(event.error.message) });
  const user32 = process.platform === "win32"
    ? dlopen("user32.dll", {
      FindWindowW: { args: ["ptr", "ptr"], returns: "ptr" },
      GetWindowRect: { args: ["ptr", "ptr"], returns: "i32" },
      SendMessageTimeoutW: { args: ["ptr", "u32", "u64", "ptr", "u32", "u32", "ptr"], returns: "i64" },
      PostMessageW: { args: ["ptr", "u32", "u64", "i64"], returns: "i32" },
      SetWindowPos: { args: ["ptr", "i64", "i32", "i32", "i32", "i32", "u32"], returns: "i32" },
      ClientToScreen: { args: ["ptr", "ptr"], returns: "i32" },
      GetCursorPos: { args: ["ptr"], returns: "i32" },
      SetCursorPos: { args: ["i32", "i32"], returns: "i32" },
    }).symbols
    : undefined;
  try {
    await app.ready;
    await sleep(300);
    const hwnd = user32?.FindWindowW(null, ptr(Buffer.from(`${title}\0`, "utf16le")));
    if (user32) {
      assert.ok(hwnd, "the window is found by its title");
      // Topmost (not activated): the cursor the clicks put over it is over it, not another window.
      assert.ok(user32.SetWindowPos(hwnd, -1, 0, 0, 0, 0, 0x1 | 0x2 | 0x10));
    }
    if (requested && (await app.inspect()).scale !== requested) {
      assert.ok(user32 && hwnd, "another scale is only set on Windows");
      const rect = new Int32Array(4);
      assert.ok(user32.GetWindowRect(hwnd, ptr(rect)));
      const dpi = Math.round(96 * requested);
      // WM_DPICHANGED, its suggested rect the window's own: it stays where it is.
      assert.ok(user32.SendMessageTimeoutW(hwnd, 0x02e0, (dpi << 16) | dpi, ptr(rect), 0, 5000, ptr(new BigUint64Array(1))));
      await sleep(500);
    }
    const snapshot = await app.inspect();
    const scale = snapshot.scale;
    if (requested) assert.equal(scale, requested, "the window's scale");
    const boxes: Record<string, Box> = {};
    for (const node of snapshot.nodes) {
      if ((BOXES as readonly string[]).includes(node.id)) boxes[node.id] = { x: node.x, y: node.y, width: node.width, height: node.height };
    }
    assert.deepEqual(Object.keys(boxes).sort(), [...BOXES].sort(), "every control is laid out");
    const para = boxes.para!;
    for (const id of CONTROLS) {
      const box = boxes[id]!;
      assert.ok(box.x >= para.x && box.y >= para.y && box.x + box.width <= para.x + para.width && box.y + box.height <= para.y + para.height,
        `${label}: ${id} lies in the paragraph`);
    }
    assert.ok(boxes.agree!.y > boxes.name!.y + boxes.name!.height - 1, `${label}: the paragraph wraps before the checkbox`);
    mkdirSync(resolve("work"), { recursive: true });
    const path = `${shot(label, requested)}.png`;
    await app.capture(path);
    writeFileSync(`${shot(label, requested)}.json`, JSON.stringify({ scale, boxes } satisfies Layout));
    const png = await readPngRgba(path);
    assert.equal(png.width, Math.round(WIDTH * scale), "capture width in device pixels");
    // Painted where it lies: ink inside each control's box.
    for (const id of CONTROLS) {
      const box = boxes[id]!;
      let ink = 0, total = 0;
      for (let y = Math.ceil(box.y * scale); y < Math.floor((box.y + box.height) * scale); y++) {
        for (let x = Math.ceil(box.x * scale); x < Math.floor((box.x + box.width) * scale); x++) {
          const i = (y * png.width + x) * 4;
          total++;
          if (png.rgba[i]! + png.rgba[i + 1]! + png.rgba[i + 2]! < 3 * 235) ink++;
        }
      }
      assert.ok(ink / total > 0.03, `${label} at ${scale}x: ${id} is painted in its box (${ink} of ${total} pixels)`);
    }
    // A click in the middle of each control, as the system sends it: device pixels, with the
    // cursor there (the window lets the pointer go when the system cursor is elsewhere), and
    // the cursor put back after.
    const press = async (id: string) => {
      const box = boxes[id]!;
      const x = Math.round((box.x + box.width / 2) * scale), y = Math.round((box.y + box.height / 2) * scale);
      if (user32 && hwnd) {
        const saved = new Int32Array(2), point = new Int32Array([x, y]);
        assert.ok(user32.GetCursorPos(ptr(saved)) && user32.ClientToScreen(hwnd, ptr(point)));
        assert.ok(user32.SetCursorPos(point[0]!, point[1]!));
        const at = (y << 16) | x;
        user32.PostMessageW(hwnd, 0x0200, 0, at);
        await sleep(200);
        user32.PostMessageW(hwnd, 0x0201, 1, at);
        user32.PostMessageW(hwnd, 0x0202, 0, at);
        await sleep(400);
        user32.SetCursorPos(saved[0]!, saved[1]!);
      } else {
        app.debug({ type: "input", action: "move", x: x / scale, y: y / scale });
        app.debug({ type: "input", action: "down" });
        app.debug({ type: "input", action: "up" });
        await sleep(400);
      }
      return app.inspect();
    };
    const field = await press("name");
    assert.equal(field.focused, "name", `${label} at ${scale}x: a click focuses the field (hovered ${field.hovered})`);
    await press("go");
    assert.equal(clicks, 1, `${label} at ${scale}x: a click presses the button`);
    await press("agree");
    assert.deepEqual(checked, [true], `${label} at ${scale}x: a click checks the checkbox`);
    const pick = (await press("pick-trigger")).nodes.find(node => node.id === "pick-trigger");
    assert.equal(pick?.control?.expanded, true, `${label} at ${scale}x: a click opens the select`);
    assert.deepEqual(errors, []);
    console.log(`[smoke-inline-controls] ${label} at ${scale}x: painted and clicked in place`);
  } finally {
    app.close();
    await app.closed;
  }
}
