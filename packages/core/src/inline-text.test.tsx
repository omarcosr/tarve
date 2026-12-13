import { expect, test } from "bun:test";
import { createApp } from "./app";
import type { NativeBridge } from "./bridge";
import { compileTree } from "./reconciler";
import { Text, Window } from "./components";
import type { NativeCommand, NativeEvent, NativeNode, SceneDocument } from "./protocol";
import { signal } from "./signal";

const textOf = (element: Parameters<typeof compileTree>[0], id: string) => compileTree(element).nodes.get(id)!;

class FakeBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  document?: SceneDocument;
  start(document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.document = document;
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void { this.commands.push(command); }
  join(): void {}
}

test("a signal inside a phrasing element moves the runs after it when its text changes", async () => {
  const bridge = new FakeBridge();
  const count = signal(1);
  let renders = 0;
  const app = createApp(() => {
    renders++;
    return <Window><Text id="t">Total <strong>{count}</strong> <em>now</em></Text></Window>;
  }, { bridge });
  const spans = (node: { runs?: { start: number; end: number }[] }) => node.runs?.map(run => [run.start, run.end]);
  try {
    await app.ready;
    const byId = (node: NativeNode): NativeNode | undefined => node.id === "t" ? node : node.children.map(byId).find(Boolean);
    const first = byId(bridge.document!.root)!;
    // UTF-8 byte offsets: "Total " is 6 bytes, then the signal's text, a space and "now".
    expect([first.text, spans(first)]).toEqual(["Total 1 now", [[6, 7], [8, 11]]]);
    bridge.commands.length = 0;
    count.value = 12345;
    await new Promise(resolve => setTimeout(resolve, 0));
    expect(renders).toBe(1);
    const patched = bridge.commands.flatMap(command => command.type === "patch" ? command.nodes : []);
    expect(patched.map(node => [node.id, node.text, spans(node)])).toEqual([["t", "Total 12345 now", [[6, 11], [12, 15]]]]);
  } finally {
    app.close();
  }
});

test("white-space follows CSS: normal collapses, pre keeps, pre-line keeps newlines", () => {
  expect(textOf(<Window><p id="t">{"  a   b \n  c  "}</p></Window>, "t").text).toBe("a b c");
  expect(textOf(<Window><p id="t" style={{ whiteSpace: "pre" }}>{"a  b\n c"}</p></Window>, "t").text).toBe("a  b\n c");
  expect(textOf(<Window><p id="t" style={{ whiteSpace: "pre-line" }}>{"a   b \n  c"}</p></Window>, "t").text).toBe("a b\nc");
  expect(textOf(<Window><Text id="t">{"one\ntwo"}</Text></Window>, "t").text).toBe("one two");
});

test("plain text takes the fast path with the same result as the run walk", () => {
  // A style-less <span> forces the per-character walk over the same pieces.
  const alphabet = [" ", "  ", "\t", "\n", "\r", "\r\n", "\f", "a", "bc", "é", "😀", "\u00a0"];
  let seed = 7;
  const random = (n: number) => { seed = (seed * 1103515245 + 12345) % 2147483648; return seed % n; };
  for (const whiteSpace of ["normal", "nowrap", "pre", "pre-wrap", "pre-line"] as const) {
    for (let round = 0; round < 200; round++) {
      const pieces = Array.from({ length: 1 + random(3) }, () => random(5) === 0 ? random(100) : Array.from({ length: random(6) }, () => alphabet[random(alphabet.length)]).join(""));
      const fast = textOf(<Window><p id="t" style={{ whiteSpace }}>{pieces}</p></Window>, "t");
      const walked = textOf(<Window><p id="t" style={{ whiteSpace }}><span>{pieces}</span></p></Window>, "t");
      expect([whiteSpace, fast.text, fast.runs]).toEqual([whiteSpace, walked.text, walked.runs]);
    }
  }
});

test("phrasing elements become runs with user-agent styles and byte offsets", () => {
  const node = textOf(<Window><p id="t">Olá <strong>forte</strong> <em>itálico</em><br />fim <mark>m</mark></p></Window>, "t");
  expect(node.text).toBe("Olá forte itálico\nfim m");
  expect(node.runs).toEqual([
    { start: 5, end: 10, style: { fontWeight: 700 } },
    { start: 11, end: 19, style: { fontStyle: "italic" } },
    { start: 24, end: 25, style: { background: "#ffff00", foreground: "#000000" } },
  ]);
});

test("run byte offsets count a lone surrogate as the replacement character UTF-8 encodes it as", () => {
  const bytes = (text: string) => new TextEncoder().encode(text).length;
  // A string cut mid-emoji (a typewriter effect) ends in a lone high surrogate; one may also sit before other text.
  for (const typed of ["a😀".slice(0, 2), "\ud83dé"]) {
    const node = textOf(<Window><p id="t">{typed}<strong>b</strong></p></Window>, "t");
    expect(node.runs).toEqual([{ start: bytes(typed), end: bytes(`${typed}b`), style: { fontWeight: 700 } }]);
  }
});

test("relative font keywords and decorations combine like CSS", () => {
  const node = textOf(<Window><p id="t" style={{ fontSize: 18 }}><strong>a<b>b</b></strong> <small>s</small> <u>x<s>y</s></u></p></Window>, "t");
  const styles = Object.fromEntries(node.runs!.map(run => [node.text!.slice(run.start, run.end), run.style]));
  expect(styles.a).toEqual({ fontWeight: 700 });
  expect(styles.b).toEqual({ fontWeight: 900 });
  expect(styles.s).toEqual({ fontSize: 15 });
  expect(styles.y).toEqual({ textDecoration: "underline line-through" });
});

test("text-transform applies to the displayed text", () => {
  expect(textOf(<Window><p id="t" style={{ textTransform: "capitalize" }}>hello big world</p></Window>, "t").text).toBe("Hello Big World");
  expect(textOf(<Window><p id="t">a <span style={{ textTransform: "uppercase" }}>b c</span></p></Window>, "t").text).toBe("a B C");
});

test("links and clickable spans inside text are click targets with handlers", () => {
  let clicks = 0;
  const tree = compileTree(<Window><p id="t">See <span id="more" onClick={() => clicks++}>more</span> or <a href="https://example.com">docs</a></p></Window>);
  const node = tree.nodes.get("t")!;
  expect(node.runs!.map(run => run.id)).toEqual(["more", "t/run:0"]);
  tree.handlers.get("more")!.onClick!();
  expect(clicks).toBe(1);
  expect(tree.handlers.has("t/run:0")).toBe(true);
});

test("font-family is inherited by every text descendant, as in CSS", () => {
  const tree = compileTree(<Window style={{ fontFamily: "Inter Variable" }}>
    <div style={{ fontFamily: "Georgia", fontStyle: "italic" }}>
      <p id="nested">a <code>b</code></p>
      <button id="button">ok</button>
    </div>
    <p id="top">c</p>
    <p id="own" style={{ fontFamily: "Arial" }}>d</p>
  </Window>);
  const style = (id: string) => tree.nodes.get(id)!.style;
  expect(style("nested")).toMatchObject({ fontFamily: "Georgia", fontStyle: "italic" });
  expect(tree.nodes.get("nested")!.runs).toEqual([{ start: 2, end: 3, style: { fontFamily: "monospace" } }]);
  expect(style("button").fontFamily).toBe("Georgia");
  expect(style("top").fontFamily).toBe("Inter Variable");
  expect(style("own").fontFamily).toBe("Arial");
  expect(compileTree(<Window><p id="t">x</p></Window>).nodes.get("t")!.style.fontFamily).toBe("system-ui");
});

test("colour, size, weight and line height are inherited by text, as in CSS", () => {
  const tree = compileTree(<Window>
    <div style={{ color: "#ff0000", fontSize: 20, fontWeight: 600, lineHeight: 1.2, textAlign: "center" }}>
      <p id="inherits">a</p>
      <p id="own" style={{ color: "#00ff00", fontSize: 12 }}>b</p>
      <button id="button">ok</button>
    </div>
    <p id="initial">c</p>
  </Window>);
  const style = (id: string) => tree.nodes.get(id)!.style;
  expect(style("inherits")).toMatchObject({ foreground: "#ff0000", fontSize: 20, fontWeight: 600, lineHeight: 1.2, textAlign: "center" });
  expect(style("own")).toMatchObject({ foreground: "#00ff00", fontSize: 12, fontWeight: 600 });
  expect(style("button").fontSize).toBe(14);
  expect(style("initial")).toMatchObject({ fontSize: 14, fontWeight: 400, lineHeight: 1.5 });
});

test("text-align left/right pass through and match-parent computes to the parent's value against its direction", () => {
  const tree = compileTree(<Window>
    <div style={{ textAlign: "right" }}><p id="right">a</p><p id="match-right" style={{ textAlign: "match-parent" }}>b</p></div>
    <div style={{ textAlign: "left" }}><p id="left">c</p></div>
    <div style={{ textAlign: "start" }}><p id="match-start" style={{ textAlign: "match-parent" }}>d</p></div>
    <div style={{ textAlign: "end" }}>
      <div id="box" style={{ textAlign: "match-parent" }}><p id="through-box">e</p></div>
    </div>
    <div style={{ textAlign: "center" }}><p id="match-center" style={{ textAlign: "match-parent" }}>f</p></div>
    <div style={{ textAlign: "justify" }}><p id="match-justify" style={{ textAlign: "match-parent" }}>g</p></div>
    <p id="match-root" style={{ textAlign: "match-parent" }}>h</p>
  </Window>);
  const align = (id: string) => tree.nodes.get(id)!.style.textAlign;
  expect(["right", "match-right", "left", "match-start", "box", "through-box", "match-center", "match-justify", "match-root"].map(align))
    .toEqual(["right", "right", "left", "left", "right", "right", "center", "justify", "left"]);
});

test("sub and sup shift the baseline like Chromium and nest", () => {
  const node = textOf(<Window><p id="t" style={{ fontSize: 18 }}>x<sup>n<sup>k</sup></sup>H<sub>2</sub></p></Window>, "t");
  const styles = Object.fromEntries(node.runs!.map(run => [node.text!.slice(run.start, run.end), run.style]));
  expect(styles.n).toEqual({ fontSize: 15, baselineShift: 7 });
  expect(styles.k).toEqual({ fontSize: 12.5, baselineShift: 13 });
  expect(styles["2"]).toEqual({ fontSize: 15, baselineShift: -4.6 });
});

test("block elements inside text are rejected", () => {
  expect(() => compileTree(<Window><p>a <div>b</div></p></Window>)).toThrow("cannot be inside text");
});
