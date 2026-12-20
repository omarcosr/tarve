// The frame layout native/src/frame.rs documents, read by decodeFrame.
import { expect, test } from "bun:test";
import { RUN_BOLD, RUN_CELL, cssColor, decodeFrame } from "../src/index";

/** A frame as the layout table lays it out: 12 header words, then rows of runs. */
function frameBytes(rows: { row: number; runs: { col: number; width: number; fg: number; bg: number; deco: number; flags: number; text: string }[] }[]): Uint8Array {
  const bytes: number[] = [];
  const push = (word: number) => { for (let shift = 0; shift < 32; shift += 8) bytes.push((word >>> shift) & 0xff); };
  // version, flags (full), 80 cols × 24 rows, shift -2, mode, offset 3, history 40, cursor 5;7, blinking beam, rows, bg, fg
  for (const word of [1, 1, 80 | (24 << 16), -2 >>> 0, 0x10, 3, 40, 5 | (7 << 16), 2 | (1 << 8), rows.length, 0xff0c0c0c, 0xffcccccc]) push(word);
  for (const { row, runs } of rows) {
    push(row | (runs.length << 16));
    for (const run of runs) {
      const text = new TextEncoder().encode(run.text);
      for (const word of [run.col | (run.width << 16), run.fg, run.bg, run.deco, run.flags | (text.length << 16)]) push(word >>> 0);
      bytes.push(...text, ...new Array((4 - (text.length % 4)) % 4).fill(0));
    }
  }
  return new Uint8Array(bytes);
}

test("a frame's header, rows and runs are read as the layout lays them out", () => {
  const bytes = frameBytes([
    { row: 3, runs: [{ col: 0, width: 5, fg: 0xff0000ff, bg: 0xff000000, deco: 0, flags: RUN_BOLD, text: "hello" }, { col: 5, width: 2, fg: 1, bg: 2, deco: 3, flags: RUN_CELL, text: "漢" }] },
    { row: 4, runs: [{ col: 0, width: 80, fg: 1, bg: 2, deco: 0, flags: 0, text: "" }] },
  ]);
  const frame = decodeFrame(bytes);
  expect(frame).toMatchObject({ full: true, cols: 80, rows: 24, shift: -2, mode: 0x10, displayOffset: 3, history: 40, cursorCol: 5, cursorRow: 7, cursorShape: "beam", cursorBlinking: true, background: 0xff0c0c0c, foreground: 0xffcccccc });
  expect(frame.changed).toEqual([
    { row: 3, runs: [{ col: 0, width: 5, fg: 0xff0000ff, bg: 0xff000000, deco: 0, flags: RUN_BOLD, text: "hello" }, { col: 5, width: 2, fg: 1, bg: 2, deco: 3, flags: RUN_CELL, text: "漢" }] },
    { row: 4, runs: [{ col: 0, width: 80, fg: 1, bg: 2, deco: 0, flags: 0, text: "" }] },
  ]);
});

test("a cut frame, or one of another version, is refused", () => {
  const bytes = frameBytes([{ row: 0, runs: [{ col: 0, width: 3, fg: 0, bg: 0, deco: 0, flags: 0, text: "abc" }] }]);
  expect(() => decodeFrame(bytes, bytes.length - 4)).toThrow();
  expect(() => decodeFrame(bytes.subarray(0, 20))).toThrow("header");
  const other = bytes.slice();
  other[0] = 2;
  expect(() => decodeFrame(other)).toThrow("version 2");
});

test("frame colours hold red in their low byte", () => {
  expect(cssColor(0xff302010)).toBe("rgb(16 32 48)");
});
