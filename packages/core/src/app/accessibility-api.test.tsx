import { expect, test } from "bun:test";
import type { NativeCommand, NativeEvent, SceneDocument } from "../protocol";
import { createApp } from "../app";
import type { NativeBridge } from "../bridge";
import { Button, Text, View, Window } from "../components";
import { Checkbox } from "../controls";
import { Surface } from "../surface";
import { compileTree } from "../reconciler";
import { memo } from "../memo";
import type { AccessibleActionEvent } from "../jsx-runtime";

class Bridge implements NativeBridge {
  commands: NativeCommand[] = [];
  private listener?: (event: NativeEvent) => void;
  start(_: SceneDocument, onEvent: (event: NativeEvent) => void): void { this.listener = onEvent; onEvent({ type: "ready" }); }
  send(command: NativeCommand): void { this.commands.push(command); }
  join(): void {}
  emit(event: NativeEvent): void { this.listener?.(event); }
}
const tick = () => new Promise(resolve => setTimeout(resolve, 0));

test("role and aria-* attributes give any element, component or HTML element its ARIA semantics", () => {
  const tree = compileTree(<Window>
    <View id="nav" role="navigation" aria-label="Main" />
    <div id="log" role="log" aria-live="assertive" aria-atomic="true" aria-relevant="additions text" aria-busy={false} />
    <Button id="bold" aria-pressed="mixed" aria-keyshortcuts="Control+B">B</Button>
    <Button id="menu" aria-expanded="false" aria-haspopup="menu" aria-controls="list other" aria-current="page">Menu</Button>
    <Checkbox id="all" checked={false} label="All" aria-checked="mixed" aria-describedby="hint" />
    <View id="bar" role="progressbar" aria-valuenow="30" aria-valuemin={0} aria-valuemax="120" aria-valuetext="30 of 120 files" />
    <input id="email" aria-invalid="spelling" aria-required="true" aria-errormessage="email-error" aria-labelledby="email-label" />
    <ul><li id="item" role="treeitem" aria-level="2" aria-posinset="3" aria-setsize="7" aria-selected="true">Leaf</li></ul>
    <h2 id="title" aria-hidden>Title</h2>
    <table id="grid" role="treegrid" aria-multiselectable aria-rowcount={40}><tr><td id="cell" aria-colindex="2">x</td></tr></table>
  </Window>);
  const aria = (id: string) => tree.nodes.get(id)!.aria;
  expect(aria("nav")).toEqual({ role: "navigation", label: "Main" });
  expect(aria("log")).toEqual({ role: "log", live: "assertive", atomic: true, relevant: "additions text", busy: false });
  expect(aria("bold")).toEqual({ pressed: "mixed", keyShortcuts: "Control+B" });
  expect(aria("menu")).toEqual({ expanded: false, hasPopup: "menu", controls: ["list", "other"], current: "page" });
  expect(aria("all")).toEqual({ checked: "mixed", describedBy: ["hint"] });
  expect(aria("bar")).toEqual({ role: "progressbar", valueNow: 30, valueMin: 0, valueMax: 120, valueText: "30 of 120 files" });
  expect(aria("email")).toEqual({ invalid: "spelling", required: true, errorMessage: "email-error", labelledBy: ["email-label"] });
  expect(aria("item")).toEqual({ role: "treeitem", level: 2, posInSet: 3, setSize: 7, selected: true });
  expect(aria("title")).toEqual({ hidden: true });
  expect(aria("grid")).toEqual({ role: "treegrid", multiselectable: true, rowCount: 40 });
  expect(aria("cell")).toEqual({ colIndex: 2 });
  // Built-in controls keep their roles: ARIA states ride beside them.
  expect(tree.nodes.get("bold")!.kind).toBe("button");
  expect(tree.nodes.get("all")!.control!.role).toBe("checkbox");
});

test("HTML elements give their role and aria-* to the node a user reaches, and sectioning elements take HTML's implicit roles", () => {
  const tree = compileTree(<Window>
    <form id="find" role="search" aria-label="Site search"><input id="q" /></form>
    <select id="size" aria-describedby="size-hint"><option value="s">S</option></select>
    <audio id="song" src="song.mp3" controls aria-label="Theme" aria-describedby="credits" />
    <video id="clip" src="clip.mp4" aria-describedby="credits" />
    <input id="agree" type="radio" name="agree" value="yes" aria-describedby="terms" />
    <input id="day" type="date" aria-label="Birthday" />
    <input id="tint" type="color" aria-describedby="tint-hint" />
    <input id="upload" type="file" aria-describedby="limits" />
    <details id="more"><summary aria-describedby="more-hint">More</summary><p>Hidden</p></details>
    <summary id="lone" aria-label="Lone">Lone</summary>
    <nav id="site" aria-label="Site"><header id="nav-header" /></nav>
    <main id="content"><section id="plain" /><section id="news" aria-label="News" /><footer id="main-footer" /></main>
    <header id="top" />
    <footer id="bottom" />
    <aside id="side" />
    <article id="post"><footer id="post-footer" /></article>
    <search id="finder" />
  </Window>);
  const aria = (id: string) => tree.nodes.get(id)!.aria;
  expect(aria("find")).toEqual({ role: "search", label: "Site search" });
  expect(aria("size-trigger")).toEqual({ describedBy: ["size-hint"] });
  expect(aria("song")).toEqual({ label: "Theme", describedBy: ["credits"] });
  expect(aria("clip")).toEqual({ describedBy: ["credits"] });
  expect(aria("agree/radio")).toEqual({ describedBy: ["terms"] });
  expect(aria("day")).toEqual({ label: "Birthday" });
  expect(aria("tint-swatch")).toEqual({ describedBy: ["tint-hint"] });
  expect(aria("upload-choose")).toEqual({ describedBy: ["limits"] });
  expect(aria("more-summary")).toEqual({ describedBy: ["more-hint"] });
  expect(aria("lone")).toEqual({ label: "Lone" });
  expect(aria("site")).toEqual({ role: "navigation", label: "Site" });
  expect(aria("content")).toEqual({ role: "main" });
  expect(aria("news")).toEqual({ role: "region", label: "News" });
  expect(aria("top")).toEqual({ role: "banner" });
  expect(aria("bottom")).toEqual({ role: "contentinfo" });
  expect(aria("side")).toEqual({ role: "complementary" });
  expect(aria("post")).toEqual({ role: "article" });
  expect(aria("finder")).toEqual({ role: "search" });
  // An unnamed section, and a header or footer inside sectioning content, are no landmarks (HTML-AAM).
  for (const id of ["plain", "nav-header", "main-footer", "post-footer"]) expect(aria(id)).toBeUndefined();
});

test("an aside, header or footer is a landmark only where HTML-AAM scopes one, a section only with a name that is not blank", () => {
  const Banner = memo((props: { id: string }) => <header id={props.id} />);
  const tree = compileTree(<Window>
    <section><aside id="section-aside" /></section>
    <article><aside id="article-aside" /><aside id="related" aria-label="Related" /></article>
    <nav><div><aside id="nav-aside" /></div></nav>
    <main><aside id="main-aside" /></main>
    <View role="main"><header id="role-main-header" /><Banner id="memo-in-main" /></View>
    <div role="region" aria-label="Region"><footer id="role-region-footer" /></div>
    <View role="group"><header id="group-header" /></View>
    <Banner id="memo-top" />
    <section id="empty" aria-label="" />
    <section id="blank" aria-label="  " />
    <section id="blank-prop" aria={{ label: " " }} />
  </Window>);
  const role = (id: string) => tree.nodes.get(id)!.aria?.role;
  for (const id of ["section-aside", "article-aside", "nav-aside", "role-main-header", "memo-in-main", "role-region-footer",
    "empty", "blank", "blank-prop"]) expect([id, role(id)]).toEqual([id, undefined]);
  expect(role("related")).toBe("complementary");
  expect(role("main-aside")).toBe("complementary");
  expect(role("group-header")).toBe("banner");
  expect(role("memo-top")).toBe("banner");
});

test("a dialog without open is not rendered, as in HTML; open, it is a dialog", () => {
  const tree = compileTree(<Window>
    <dialog id="closed" style={{ display: "flex" }}><p id="secret">Secret</p></dialog>
    <dialog id="shown" open><p>Hello</p></dialog>
  </Window>);
  expect(tree.nodes.get("closed")!.style.display).toBe("none");
  const shown = tree.nodes.get("shown")!;
  expect(shown.aria).toEqual({ role: "dialog" });
  expect(shown.style.display).not.toBe("none");
});

test("the aria prop and aria-* attributes of one element merge, the later winning a key", () => {
  const tree = compileTree(<Window>
    <View id="a" role="dialog" aria={{ modal: true, label: "Prop" }} aria-label="Attribute" />
    <View id="b" aria-label="Attribute" aria={{ label: "Prop", describedBy: ["x"] }} />
  </Window>);
  expect(tree.nodes.get("a")!.aria).toEqual({ role: "dialog", modal: true, label: "Attribute" });
  expect(tree.nodes.get("b")!.aria).toEqual({ label: "Prop", describedBy: ["x"] });
});

test("a canvas or surface declares virtual accessible nodes; an assistive technology's action on one reaches onAccessibleAction", async () => {
  const bridge = new Bridge();
  const actions: AccessibleActionEvent[] = [];
  const nodes = [
    { id: "bar-1", role: "button" as const, label: "January", x: 0, y: 0, width: 20, height: 80, actions: ["click" as const] },
    { id: "zoom", role: "slider" as const, label: "Zoom", valueNow: 2, valueMin: 1, valueMax: 8, x: 0, y: 90, width: 100, height: 10, actions: ["increment" as const, "setValue" as const] },
  ];
  const app = createApp(() => (
    <Window>
      <canvas id="chart" width={100} height={100} role="figure" aria-label="Sales" aria={{ nodes }} onAccessibleAction={event => actions.push(event)} />
      <Surface id="video" aria={{ nodes: [{ id: "play", role: "button", label: "Play", x: 0, y: 0, width: 40, height: 40, actions: ["click"] }] }}
        onAccessibleAction={event => actions.push(event)} />
    </Window>
  ), { bridge });
  await app.ready;
  bridge.emit({ type: "accessibleAction", id: "chart", node: "bar-1", action: "click" });
  bridge.emit({ type: "accessibleAction", id: "chart", node: "zoom", action: "setValue", value: 5 });
  bridge.emit({ type: "accessibleAction", id: "video", node: "play", action: "click" });
  expect(actions).toEqual([
    { node: "bar-1", action: "click" },
    { node: "zoom", action: "setValue", value: 5 },
    { node: "play", action: "click" },
  ]);
  const document = compileTree(<Window>
    <canvas id="chart" width={100} height={100} role="figure" aria-label="Sales" aria={{ nodes }} />
  </Window>);
  expect(document.nodes.get("chart")!.aria).toEqual({ role: "figure", label: "Sales", nodes });
  app.close();
});

test("app.announce asks native to have screen readers say the text, politely unless assertive", async () => {
  const bridge = new Bridge();
  const app = createApp(() => <Window><Text>Inbox</Text></Window>, { bridge });
  await app.ready;
  app.announce("3 new messages");
  app.announce("Connection lost", { politeness: "assertive" });
  app.announce("");
  await tick();
  expect(bridge.commands.filter(command => command.type === "announce")).toEqual([
    { type: "announce", text: "3 new messages" },
    { type: "announce", text: "Connection lost", politeness: "assertive" },
  ]);
  app.close();
});

test("a state that changes sends its node again", async () => {
  const bridge = new Bridge();
  let expanded = false;
  const app = createApp(() => <Window><Button id="menu" aria-expanded={expanded} onClick={() => { expanded = !expanded; }}>Menu</Button></Window>, { bridge });
  await app.ready;
  const before = bridge.commands.length;
  bridge.emit({ type: "click", id: "menu" });
  await tick();
  expect(JSON.stringify(bridge.commands.slice(before))).toContain('"expanded":true');
  app.close();
});
