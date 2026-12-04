import { describe, expect, test } from "bun:test";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { NativeCommand, SceneDocument } from "../protocol";
import { NodeSetsCommand } from "../app/node-sets";
import { decodeWire, encodeCommand, encodeDocument, WIRE_VERSION, WireWriter } from "./wire";
import { NODE_PROPS, STYLE_KEYS } from "./wire-keys";

const fixtures = join(import.meta.dir, "../../../../tests/fixtures/wire");

/** What native reads from the command's JSON: undefined dropped, non-finite numbers null. */
const asJson = <T>(value: T): T => JSON.parse(JSON.stringify(value)) as T;

/** Equal styles as one object, as the reconciler shares them (the frame writes each once). */
function shareStyles<T>(value: T): T {
  const known = new Map<string, unknown>();
  const visit = (item: unknown): void => {
    if (Array.isArray(item)) return item.forEach(visit);
    if (!item || typeof item !== "object") return;
    const record = item as Record<string, unknown>;
    if (typeof record.kind === "string" && record.style && typeof record.style === "object") {
      const key = JSON.stringify(record.style);
      if (!known.has(key)) known.set(key, record.style);
      record.style = known.get(key);
    }
    Object.values(record).forEach(visit);
  };
  visit(value);
  return value;
}

const isDocument = (value: object): value is SceneDocument => "root" in value && "window" in value && !("type" in value);
const encode = (value: NativeCommand | SceneDocument) =>
  (isDocument(value) ? encodeDocument(value) : encodeCommand(value as NativeCommand)).frame().slice();

describe("wire frames", () => {
  test("the cross-language golden frames are what the encoder writes (native reads them: wire::tests)", () => {
    const names = readdirSync(fixtures).filter(name => name.endsWith(".json"));
    expect(names.length).toBeGreaterThanOrEqual(8);
    for (const name of names) {
      const value = shareStyles(JSON.parse(readFileSync(join(fixtures, name), "utf8")));
      const bytes = encode(value);
      const golden = join(fixtures, name.replace(/\.json$/, ".bin"));
      if (process.env.TARVE_UPDATE_WIRE_FIXTURES || !existsSync(golden)) writeFileSync(golden, bytes);
      expect([name, Buffer.from(bytes).toString("hex")]).toEqual([name, readFileSync(golden).toString("hex")]);
      expect([name, decodeWire(bytes)]).toEqual([name, asJson(value)]);
    }
  });

  test("a frame is smaller than the JSON of a document with repeated styles", () => {
    const document = shareStyles(JSON.parse(readFileSync(join(fixtures, "document.json"), "utf8")) as SceneDocument);
    const rows = Array.from({ length: 500 }, (_, index) => ({
      id: `r${index}`, kind: "row", style: { height: 36, shrink: 0, direction: "row", gap: 12 }, children: [
        { id: `t${index}`, kind: "text", style: { flex: 1, fontSize: 14, foreground: "#e6e6e6" }, children: [], text: `Record ${index}` },
      ],
    }));
    document.root.children = shareStyles(rows) as never;
    const bytes = encode(document).length;
    expect(bytes).toBeLessThan(new TextEncoder().encode(JSON.stringify(document)).length / 2);
  });

  test("random trees round-trip", () => {
    let seed = 0x2545f491;
    const random = () => ((seed = (Math.imul(seed ^ (seed >>> 15), 0x2c1b3c6d) + 0x6d2b79f5) | 0) >>> 0) / 2 ** 32;
    const below = (n: number) => Math.floor(random() * n);
    const pick = <T>(items: readonly T[]) => items[below(items.length)]!;
    const text = () => Array.from({ length: below(6) }, () => pick(["a", "Row ", "é", "漢", "🙂", '"q"', "\\", "\n", "#fff", "x".repeat(60)])).join("");
    const number = () => pick([() => below(2000) - 1000, () => below(64) / 8 + 0.125, () => below(1000) / 10 + 0.01, () => -(2 ** 40) - below(9), () => 0, () => -0, () => NaN, () => 2 ** 31])();
    const value = (depth: number): unknown => {
      switch (below(depth > 2 ? 5 : 8)) {
        case 0: return null;
        case 1: return random() < 0.5;
        case 2: return number();
        case 3: return text();
        case 4: return "#" + below(0xffffff).toString(16).padStart(6, "0");
        case 5: return Array.from({ length: below(4) }, () => value(depth + 1));
        case 6: return undefined;
        default: return style(depth + 1);
      }
    };
    const style = (depth: number) => {
      const result: Record<string, unknown> = {};
      for (let count = below(6); count > 0; count--) {
        const [name, values] = pick(STYLE_KEYS);
        result[random() < 0.1 ? "customKey" : name] = values && random() < 0.7 ? pick(values) : value(depth);
      }
      return result;
    };
    let ids = 0;
    const node = (depth: number): Record<string, unknown> => {
      const result: Record<string, unknown> = { id: `n${++ids}`, kind: pick(["view", "row", "text", "button"]), children: [] };
      if (random() < 0.8) result.style = style(0);
      for (const name of NODE_PROPS) if (random() < 0.05) result[name] = value(1);
      if (random() < 0.1) result.unknownProp = value(1);
      if (depth < 4) result.children = Array.from({ length: below(4) }, () => node(depth + 1));
      return result;
    };
    for (let round = 0; round < 300; round++) {
      const command = pick<() => NativeCommand>([
        () => ({ type: "update", root: node(0) }) as never,
        () => ({ type: "patch", nodes: Array.from({ length: below(4) }, () => node(4)) }) as never,
        () => ({ type: "mutate", mutations: [{ type: "create", node: node(3) }, { type: "children", id: "n1", children: [text(), "b"] }, { type: "remove", id: "n2" }] }) as never,
        () => ({ type: "setNodes", nodes: [{ id: "a", style: style(0) as never }, { id: "b", text: text() }] }),
        () => ({ type: "toWindow", window: text() || "w", command: { type: "windowTitle", title: text() } }),
      ])();
      const bytes = encode(command);
      const expected = asJson(command) as { type: string; nodes?: { style?: Record<string, unknown> }[] };
      // setNodes keeps a key JSON drops (undefined) as null: native clears it.
      if (expected.type === "setNodes") {
        const original = (command as { nodes: { style?: Record<string, unknown> }[] }).nodes;
        expected.nodes!.forEach((set, index) => {
          const source = original[index]!.style;
          if (source) set.style = Object.fromEntries(Object.entries(source).map(([key, item]) => [key, item === undefined ? null : asJson([item])[0]]));
        });
      }
      expect(decodeWire(bytes)).toEqual(expected as never);
    }
  });

  test("a signal flush writes one record per run of sets of a node", () => {
    const command = new NodeSetsCommand();
    command.addValue("a", "background", "#ff0000");
    command.addValue("a", "opacity", 0.25);
    command.add("a", undefined, "Clicks: 1");
    command.add("b", { width: 10, height: undefined }, undefined);
    command.addValue("a", "display", "none");
    command.addValue("c", "left", 0.1);
    command.addValue("c", "top", -3);
    command.addValue("c", "width", 2 ** 40 + 0.5);
    command.addValue("c", "height", NaN);
    command.addValue("c", "opacity", Infinity);
    command.addValue("c", "customKey", 1.5);
    expect(decodeWire(encode(command as never))).toEqual({
      type: "setNodes",
      nodes: [
        { id: "a", style: { background: "#ff0000", opacity: 0.25 }, text: "Clicks: 1" },
        { id: "b", style: { width: 10, height: null } },
        { id: "a", style: { display: "none" } },
        { id: "c", style: { left: 0.1, top: -3, width: 2 ** 40 + 0.5, height: null, opacity: null, customKey: 1.5 } },
      ],
    });
    // Read as a plain command it is the sets as they were added.
    expect(command.toJSON().nodes).toHaveLength(11);
  });

  test("one writer serves every frame, and strings shared within a frame only", () => {
    const out = new WireWriter();
    const first = encodeCommand({ type: "windowTitle", title: "a" }, out).frame().slice();
    const patch: NativeCommand = { type: "patch", nodes: [{ id: "x", kind: "text", style: { foreground: "#fff" }, children: [], text: "a" }] };
    encodeCommand(patch, out);
    expect(decodeWire(out.frame())).toEqual(asJson(patch));
    expect(decodeWire(first)).toEqual({ type: "windowTitle", title: "a" });
  });

  test("a reused writer writes strings of earlier frames as they are, while new ones keep coming", () => {
    const out = new WireWriter();
    const handles: string[] = [];
    for (let frame = 0; frame < 1200; frame++) {
      const command = new NodeSetsCommand();
      for (let ball = 0; ball < 20; ball++) command.addValue(`stage/children/0/k:${ball}`, "left", frame + ball / 3);
      command.add("label", undefined, `fps ${frame} é 漢`);
      command.add(`n${frame}`, { foreground: `token-${frame % 7}` }, undefined);
      expect(decodeWire(encodeCommand(command as never, out).frame(), handles)).toEqual(asJson(command.toJSON()));
    }
  });

  test("a reused writer's node sets read back frame after frame, new nodes and odd records among them", () => {
    const out = new WireWriter();
    const handles: string[] = [];
    const first = new NodeSetsCommand();
    for (let ball = 0; ball < 3; ball++) {
      first.addValue(`b${ball}`, "left", ball + 0.5);
      first.addValue(`b${ball}`, "top", -ball);
    }
    first.add("label", undefined, "fps 1");
    const second = new NodeSetsCommand();
    second.addValue("b1", "left", 7);
    second.addValue("b0", "left", 1.25);
    second.addValue("b0", "top", NaN);
    second.addValue("b3", "left", -0);
    second.addValue("b2", "top", 4);
    second.addValue("b0", "left", 2);
    const inWindow = new NodeSetsCommand();
    inWindow.addValue("b3", "left", 1);
    inWindow.addValue("w0", "left", 0.75);
    const third = new NodeSetsCommand();
    third.addValue("b3", "left", 9.5);
    third.addValue("b3", "top", 8);
    third.addValue("b1", "left", 2 ** 40 + 0.5);
    third.addValue("b1", "top", 1);
    third.add("b2", { background: "#00ff00" }, "x");
    const frames = [
      encodeCommand(first as never, out).frame().slice(),
      encodeCommand(second as never, out).frame().slice(),
      encodeCommand({ type: "toWindow", window: "w", command: inWindow as never }, out).frame().slice(),
      encodeCommand(third as never, out).frame().slice(),
    ];
    expect(frames.map(frame => decodeWire(frame, handles))).toEqual([
      { type: "setNodes", nodes: [
        { id: "b0", style: { left: 0.5, top: 0 } }, { id: "b1", style: { left: 1.5, top: -1 } },
        { id: "b2", style: { left: 2.5, top: -2 } }, { id: "label", text: "fps 1" },
      ] },
      { type: "setNodes", nodes: [
        { id: "b1", style: { left: 7 } }, { id: "b0", style: { left: 1.25, top: null } },
        { id: "b3", style: { left: 0 } }, { id: "b2", style: { top: 4 } }, { id: "b0", style: { left: 2 } },
      ] },
      { type: "toWindow", window: "w", command: { type: "setNodes", nodes: [{ id: "b3", style: { left: 1 } }, { id: "w0", style: { left: 0.75 } }] } },
      { type: "setNodes", nodes: [
        { id: "b3", style: { left: 9.5, top: 8 } }, { id: "b1", style: { left: 2 ** 40 + 0.5, top: 1 } },
        { id: "b2", style: { background: "#00ff00" }, text: "x" },
      ] },
    ]);
    // Native reads the same frames in order (wire::tests).
    frames.forEach((frame, index) => {
      const golden = join(fixtures, `sets-${index + 1}.frame`);
      if (process.env.TARVE_UPDATE_WIRE_FIXTURES || !existsSync(golden)) writeFileSync(golden, frame);
      expect(Buffer.from(frame).toString("hex")).toEqual(readFileSync(golden).toString("hex"));
    });
  });

  test("ids a frame never sent named are declared again", () => {
    const out = new WireWriter();
    const native: string[] = [];
    const sets = (...ids: string[]) => {
      const command = new NodeSetsCommand();
      for (const id of ids) command.addValue(id, "left", 1);
      return command;
    };
    const expected = (...ids: string[]) => ({ type: "setNodes" as const, nodes: ids.map(id => ({ id, style: { left: 1 } })) });
    decodeWire(encodeCommand(sets("a") as never, out).frame(), native);
    const throwing = sets("b");
    throwing.add("c", { get left(): number { throw new Error("boom"); } }, undefined);
    expect(() => encodeCommand(throwing as never, out)).toThrow("boom");
    expect(decodeWire(encodeCommand(sets("b", "a") as never, out).frame(), native)).toEqual(expected("b", "a"));
    // A frame native refused: the bridge makes the writer forget.
    encodeCommand(sets("d") as never, out);
    out.forgetHandles();
    expect(decodeWire(encodeCommand(sets("d", "b") as never, out).frame(), native)).toEqual(expected("d", "b"));
  });

  test("corrupt frames are errors", () => {
    const bytes = encode(JSON.parse(readFileSync(join(fixtures, "update.json"), "utf8")));
    for (let length = 0; length < bytes.length; length += 7) expect(() => decodeWire(bytes.subarray(0, length))).toThrow();
    const newer = bytes.slice();
    newer[4] = WIRE_VERSION + 1;
    expect(() => decodeWire(newer)).toThrow("Wire version mismatch");
  });
});
