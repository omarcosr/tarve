// The TVCL list a TypeScript `<canvas>` node carries, as the parity comparison reads it: every op
// with its arguments, and an error for what native's reader would not take.
//   bun test rust/parity/lib/canvas-list.test.ts
import { expect, test } from "bun:test";
import { CanvasRenderingContext2D } from "@tarve/core";
import { canvasOps } from "./canvas-list";

function list(draw: (context: CanvasRenderingContext2D) => void): { list: { bytes: Uint8Array }; images?: unknown[] } {
  const context = new CanvasRenderingContext2D(20, 10);
  draw(context);
  return context.payload() as unknown as { list: { bytes: Uint8Array }; images?: unknown[] };
}

test("a list reads as its ops with their arguments", () => {
  const payload = list(context => {
    context.fillStyle = "#ff000080";
    context.fillRect(1, 2, 3, 4);
    context.font = "italic 12px serif";
    context.fillText("Hi", 5, 6);
  });
  expect(canvasOps(payload)).toEqual({
    width: 20, height: 10, clears: false, opaque: false, images: [],
    ops: [
      { op: "fill", rule: "nonzero", paint: { kind: "solid", color: "#ff000080" }, path: [["M", 1, 2], ["L", 4, 2], ["L", 4, 6], ["L", 1, 6], ["Z"]] },
      {
        op: "text", align: "start", baseline: "alphabetic", stroke: false, italic: true, maxWidth: null, color: "#ff000080",
        x: 5, y: 6, size: 12, weight: 400, lineWidth: 1, family: "serif", text: "Hi",
      },
    ],
  });
});

test("an unknown op, trailing bytes or a cut list is an error", () => {
  const { list: { bytes } } = list(context => context.fillRect(0, 0, 1, 1));
  const with_ = (extra: number[]) => ({ list: { bytes: new Uint8Array([...bytes, ...extra]) } });
  expect(() => canvasOps(with_([99, 0, 0, 0]))).toThrow("unknown canvas op 99");
  expect(() => canvasOps(with_([0, 0]))).toThrow("truncated");
  expect(() => canvasOps({ list: { bytes: bytes.subarray(0, bytes.length - 4) } })).toThrow("truncated");
  expect(() => canvasOps({ list: {} })).toThrow("without its list's bytes");
});
