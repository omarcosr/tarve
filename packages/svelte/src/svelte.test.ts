import { afterEach, describe, expect, test } from "bun:test";
import type { NativeCommand, NativeEvent, NativeNode, SceneDocument } from "@tarve/core/protocol";
import type { NativeBridge } from "@tarve/core/bridge";
import { registerSvelte } from "./bun";

registerSvelte({ onWarning: () => {} });
const { mount, TEvent } = await import("./index");
const { documentInstance, windowInstance } = await import("./dom");
const { default: Counter } = await import("./fixtures/Counter.svelte");
const { default: Colors } = await import("./fixtures/Colors.svelte");
const { default: Cascade } = await import("./fixtures/Cascade.svelte");
const { default: Todos } = await import("./fixtures/Todos.svelte");
const { default: TodoApp } = await import("../../../examples/svelte/App.svelte");
const { default: Bench } = await import("../bench/Bench.svelte");
const { default: Forms } = await import("./fixtures/Forms.svelte");
const { default: Events } = await import("./fixtures/Events.svelte");
const { default: Themed } = await import("./fixtures/Themed.svelte");
const { default: Transitions } = await import("./fixtures/Transitions.svelte");
const { default: Extras } = await import("./fixtures/Extras.svelte");
const { default: Titled } = await import("./fixtures/Titled.svelte");
const { default: HeadTitle } = await import("./fixtures/HeadTitle.svelte");
const { default: ComponentBar } = await import("./fixtures/ComponentBar.svelte");
const { default: Plain } = await import("./fixtures/Plain.svelte");
const { default: Visible } = await import("./fixtures/Visible.svelte");
const { default: Rich } = await import("./fixtures/Rich.svelte");
const { default: VideoFixture } = await import("./fixtures/Video.svelte");
const { default: FlexItems } = await import("./fixtures/FlexItems.svelte");
const { default: HtmlClass } = await import("./fixtures/HtmlClass.svelte");
const { default: Inert } = await import("./fixtures/Inert.svelte");
const { default: Direction } = await import("./fixtures/Direction.svelte");
const { default: Aria } = await import("./fixtures/Aria.svelte");

class FakeBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  document?: SceneDocument;
  private listener?: (event: NativeEvent) => void;
  start(document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.document = document;
    this.listener = onEvent;
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void { this.commands.push(command); }
  join(): void {}
  emit(event: NativeEvent): void { this.listener?.(event); }
}

/** A bridge that answers synchronous requests (layout reads, the selection) like native. */
class SyncBridge extends FakeBridge {
  boxes: Record<string, { width: number; height: number; x: number; y: number; borderWidth: number; borderHeight: number }> = {};
  selection = { target: null as string | null, anchor: 0, focus: 0 };
  requestSync(command: NativeCommand & { requestId: string }): NativeEvent | undefined {
    this.send(command);
    if (command.type === "layout") return { type: "layout", requestId: command.requestId, boxes: Object.fromEntries(command.ids.flatMap(id => this.boxes[id] ? [[id, this.boxes[id]!]] : [])) };
    if (command.type === "selection") return { type: "selection", requestId: command.requestId, ...this.selection };
    return undefined;
  }
}

function find(node: NativeNode, predicate: (node: NativeNode) => boolean): NativeNode | undefined {
  if (predicate(node)) return node;
  for (const child of node.children) {
    const found = find(child, predicate);
    if (found) return found;
  }
  return undefined;
}

function textOf(node: NativeNode): string {
  return (node.text ?? "") + node.children.map(textOf).join("");
}

const settle = async () => { for (let index = 0; index < 6; index++) await Promise.resolve(); };

let cleanup: (() => Promise<void>) | undefined;
afterEach(async () => { await cleanup?.(); cleanup = undefined; });

function start<T extends Record<string, any>>(component: any, props?: Record<string, unknown>) {
  const bridge = new FakeBridge();
  const mounted = mount<Record<string, any>, T>(component, { bridge, props, window: { title: "Svelte", width: 400, height: 300 } });
  cleanup = mounted.unmount;
  return { bridge, mounted };
}

describe("@tarve/svelte", () => {
  test("renders a component into the native document", async () => {
    const { bridge, mounted } = start(Counter, { start: 0 });
    await mounted.app.ready;
    const root = bridge.document!.root;
    expect(textOf(find(root, node => node.id.endsWith("increment"))!)).toBe("Clicked 0");
    expect(textOf(find(root, node => node.id.endsWith("doubled"))!)).toBe("Doubled: 0");
    expect(bridge.document!.window.title).toBe("Count 0");
  });

  test("a click updates only the elements Svelte changed", async () => {
    const { bridge, mounted } = start(Counter, { start: 0 });
    await mounted.app.ready;
    const button = find(bridge.document!.root, node => node.id.endsWith("increment"))!;
    bridge.emit({ type: "click", id: button.id } as NativeEvent);
    await settle();
    const commands = bridge.commands.filter(command => command.type === "patch" || command.type === "mutate" || command.type === "update");
    expect(commands.length).toBe(1);
    const command = commands[0]!;
    expect(command.type).toBe("patch");
    const texts = (command as { nodes: NativeNode[] }).nodes.map(node => node.text);
    expect(texts).toContain("Clicked 1");
    expect(texts).toContain("Doubled: 2");
  });

  test("blocks create and remove native nodes", async () => {
    const { bridge, mounted } = start(Counter, { start: 1 });
    await mounted.app.ready;
    expect(find(bridge.document!.root, node => node.id.endsWith("many"))).toBeUndefined();
    const button = find(bridge.document!.root, node => node.id.endsWith("increment"))!;
    bridge.emit({ type: "click", id: button.id } as NativeEvent);
    await settle();
    const mutate = bridge.commands.find(command => command.type === "mutate") as Extract<NativeCommand, { type: "mutate" }>;
    expect(mutate.mutations.some(mutation => mutation.type === "create" && textOf(mutation.node) === "many")).toBe(true);
  });

  test("scoped CSS styles the elements it selects", async () => {
    const { bridge, mounted } = start(Counter);
    await mounted.app.ready;
    const button = find(bridge.document!.root, node => node.id.endsWith("increment"))!;
    expect(button.style.hover?.background).toBe("#eeeeee");
  });

  test("currentColor is the element's text colour in every paint, and invalid declarations are dropped", async () => {
    const { bridge, mounted } = start<{ heat(): void; paint(color: string): void }>(Colors);
    await mounted.app.ready;
    const byId = (id: string) => find(bridge.document!.root, node => node.id === id)!;
    expect(byId("line").style.borderColor).toBe("#ff0000");
    expect(byId("line").style.boxShadow).toEqual([{ x: 0, y: 1, blur: 2, spread: 0, color: "#ff000080" }]);
    const mark = find(bridge.document!.root, node => node.style.background === "#123456" || !!node.runs?.some(run => (run.style as { background?: string }).background === "#123456"));
    expect(mark).toBeDefined();
    const { background, textAlign, filter, borderWidth } = byId("broken").style;
    expect({ background, textAlign, filter, borderWidth }).toEqual({ background: "#101010", textAlign: undefined, filter: undefined, borderWidth: undefined });
    // Native takes one decoration line on a box.
    expect(byId("item").style.textDecoration).toBe("underline");
    expect(find(byId("ruled"), node => !!node.style.textDecoration)?.style.textDecoration).toBe("underline");
    expect(byId("link").style.hover?.borderColor).toBe("#ff0000");
    // The colour an ancestor changes, by class or inline, reaches the paints that follow it.
    const borderAfter = async (id: string, change: () => void) => {
      bridge.commands.length = 0;
      change();
      await settle();
      return bridge.commands.flatMap(command => command.type === "patch" ? command.nodes : []).find(node => node.id === id)?.style.borderColor;
    };
    expect(await borderAfter("line", () => mounted.component.heat())).toBe("#0000ff");
    expect(await borderAfter("inline", () => mounted.component.paint("#00ff00"))).toBe("#00ff00");
  });

  test("em lengths follow a font size an ancestor changes; nested rules and !important reach the native tree", async () => {
    const { bridge, mounted } = start<{ grow(): void; set(size: string): void; pad(size: string): void }>(Cascade);
    await mounted.app.ready;
    const style = (id: string) => find(bridge.document!.root, node => node.id === id)!.style;
    expect([style("deep").padding, style("inline").padding, style("card").padding, style("title").opacity, style("title").gap]).toEqual([20, 10, 9, 0.5, 3]);
    const patched = async (id: string, change: () => void) => {
      bridge.commands.length = 0;
      change();
      await settle();
      return bridge.commands.flatMap(command => command.type === "patch" ? command.nodes : []).find(node => node.id === id)?.style.padding;
    };
    expect(await patched("deep", () => mounted.component.grow())).toBe(32);
    expect(await patched("inline", () => mounted.component.set("12px"))).toBe(12);
    expect(await patched("card", () => mounted.component.pad("30px"))).toBeUndefined();
  });

  test("bind:value and keyed each", async () => {
    const { bridge, mounted } = start<{ rename(index: number, label: string): void; removeFirst(): void }>(Todos, { size: 3 });
    await mounted.app.ready;
    const input = find(bridge.document!.root, node => node.id.endsWith("draft") && node.kind === "input")!;
    bridge.emit({ type: "change", id: input.id, value: "milk" } as NativeEvent);
    await settle();
    expect(bridge.commands.some(command => command.type === "patch" && command.nodes.some(node => node.text === "milk"))).toBe(true);
    const add = find(bridge.document!.root, node => node.id.endsWith("add"))!;
    bridge.commands.length = 0;
    bridge.emit({ type: "click", id: add.id } as NativeEvent);
    await settle();
    const mutate = bridge.commands.find(command => command.type === "mutate") as Extract<NativeCommand, { type: "mutate" }>;
    const created = mutate.mutations.filter(mutation => mutation.type === "create");
    // A create carries the new nodes under it.
    const createdWith = (suffix: string) => created.some(mutation => find(mutation.node, node => node.id.endsWith(suffix)) !== undefined);
    expect(createdWith("item-3")).toBe(true);
    // Existing rows keep their native nodes: no remove, no re-create.
    expect(mutate.mutations.some(mutation => mutation.type === "remove")).toBe(false);
    expect(createdWith("item-0")).toBe(false);
  });

  test("the window title follows <svelte:head><title>", async () => {
    const { bridge, mounted } = start(Counter, { start: 4 });
    await mounted.app.ready;
    expect(bridge.document!.window.title).toBe("Count 4");
  });

  test("changing one row of a large list patches only that row", async () => {
    const { bridge, mounted } = start<{ rename(index: number, label: string): void; removeFirst(): void }>(Todos, { size: 500 });
    await mounted.app.ready;
    bridge.commands.length = 0;
    mounted.component.rename(250, "renamed");
    await settle();
    expect(bridge.commands).toHaveLength(1);
    const patch = bridge.commands[0] as Extract<NativeCommand, { type: "patch" }>;
    expect(patch.type).toBe("patch");
    expect(patch.nodes.map(node => node.text)).toEqual(["renamed"]);

    bridge.commands.length = 0;
    mounted.component.removeFirst();
    await settle();
    const mutate = bridge.commands[0] as Extract<NativeCommand, { type: "mutate" }>;
    expect(mutate.type).toBe("mutate");
    const removed = mutate.mutations.filter(mutation => mutation.type === "remove").map(mutation => (mutation as { id: string }).id);
    expect(removed.some(id => id.endsWith("item-0"))).toBe(true);
    expect(mutate.mutations.some(mutation => mutation.type === "create")).toBe(false);
  });

  test("the todo example adds, filters and checks items", async () => {
    const { bridge, mounted } = start(TodoApp);
    await mounted.app.ready;
    const byId = (suffix: string) => find(bridge.document!.root, node => node.id.endsWith(suffix));
    const patched = () => bridge.commands.flatMap(command => command.type === "patch" ? command.nodes
      : command.type === "mutate" ? command.mutations.flatMap(mutation => mutation.type === "patch" || mutation.type === "create" ? [mutation.node] : []) : []);
    const footer = () => patched().filter(node => node.id.endsWith("footer")).at(-1)?.text;
    expect(textOf(byId("footer")!)).toBe("1 of 2 open");
    expect(bridge.document!.window.title).toBe("Svelte todos · 1 left");
    bridge.emit({ type: "change", id: byId("draft")!.id, value: "Ship it" } as NativeEvent);
    await settle();
    bridge.emit({ type: "submit", id: byId("draft")!.id, value: "Ship it" } as NativeEvent);
    await settle();
    expect(footer()).toBe("2 of 3 open");
    const created = bridge.commands.flatMap(command => command.type === "mutate" ? command.mutations : []).filter(mutation => mutation.type === "create");
    expect(created.some(mutation => mutation.type === "create" && find(mutation.node, node => node.text === "Ship it") !== undefined)).toBe(true);
    bridge.emit({ type: "click", id: byId("filter-done")!.id } as NativeEvent);
    await settle();
    const removes = bridge.commands.flatMap(command => command.type === "mutate" ? command.mutations : []).filter(mutation => mutation.type === "remove");
    expect(removes.length).toBeGreaterThan(0);
    expect(patched().some(node => node.id.endsWith("filter-done") && node.style.background === "#2563eb")).toBe(true);
  });

  test("moving keyed rows keeps their native nodes", async () => {
    const { bridge, mounted } = start<{ swap(): void; update(index: number): void }>(Bench, { size: 50 });
    await mounted.app.ready;
    bridge.commands.length = 0;
    mounted.component.swap();
    await settle();
    const mutations = bridge.commands.flatMap(command => command.type === "mutate" ? command.mutations : []);
    expect(mutations.length).toBeGreaterThan(0);
    expect(mutations.every(mutation => mutation.type === "children")).toBe(true);
    bridge.commands.length = 0;
    mounted.component.update(10);
    await settle();
    expect(bridge.commands).toHaveLength(1);
    expect((bridge.commands[0] as Extract<NativeCommand, { type: "patch" }>).nodes.map(node => node.text)).toEqual(["row 10!"]);
  });

  test("a row button toggles its own row", async () => {
    const { bridge, mounted } = start(Bench, { size: 5 });
    await mounted.app.ready;
    const buttons: NativeNode[] = [];
    const collect = (node: NativeNode) => { if (node.kind === "button") buttons.push(node); node.children.forEach(collect); };
    collect(bridge.document!.root);
    expect(buttons).toHaveLength(5);
    bridge.emit({ type: "click", id: buttons[3]!.id } as NativeEvent);
    await settle();
    const patch = bridge.commands.find(command => command.type === "patch") as Extract<NativeCommand, { type: "patch" }>;
    expect(patch.nodes.map(node => [node.id, node.text])).toEqual([[buttons[3]!.id, "Undo"]]);
  });

  test("select, checkbox group and radio group bindings", async () => {
    const { bridge, mounted } = start<{ setChoice(value: string): void }>(Forms);
    await mounted.app.ready;
    const node = (suffix: string) => find(bridge.document!.root, item => item.id.endsWith(suffix))!;
    const latest = (suffix: string) => {
      const patched = bridge.commands.flatMap(command => command.type === "patch" ? command.nodes : command.type === "mutate" ? command.mutations.flatMap(mutation => "node" in mutation ? [mutation.node] : []) : []);
      return patched.filter(item => item.id.endsWith(suffix)).at(-1)?.text ?? textOf(node(suffix));
    };
    expect(textOf(node("choice"))).toBe("b");
    expect(textOf(node("picked"))).toBe("two");
    mounted.component.setChoice("a");
    await settle();
    expect(latest("choice")).toBe("a");
    bridge.emit({ type: "click", id: node("choc").id } as NativeEvent);
    await settle();
    expect(latest("flavours")).toBe("mint,choc");
    // A native choice reaches Svelte as a change event on the select (object values too).
    const objects = mounted.target.querySelector("select#objects")!;
    expect(objects.selectedIndex).toBe(1);
    objects.selectedIndex = 0;
    objects.dispatchEvent(new TEvent("change", { bubbles: true }));
    await settle();
    expect(latest("picked")).toBe("one");
    expect(mounted.target.querySelectorAll("option:checked").map(option => option.text)).toEqual(["A", "one"]);
    const radio = find(bridge.document!.root, item => item.id.startsWith(node("size-s").id + "/") && item.control?.role === "radio")!;
    bridge.emit({ type: "click", id: radio.id } as NativeEvent);
    await settle();
    expect(latest("size")).toBe("s");
  });

  test("inert is a boolean, written as an attribute or bound to a value", async () => {
    const { bridge, mounted } = start<{ setLocked(value: boolean): void }>(Inert);
    await mounted.app.ready;
    const node = (suffix: string) => find(bridge.document!.root, item => item.id.endsWith(suffix))!;
    expect(node("static").inert).toBe(true);
    expect(node("bound").inert).toBe(true);
    mounted.component.setLocked(false);
    await settle();
    const patched = bridge.commands.flatMap(command => command.type === "patch" ? command.nodes : []);
    expect(patched.filter(item => item.id.endsWith("bound")).map(item => item.inert)).toEqual([undefined]);
  });

  test("role and aria-* attributes, the implicit roles of landmark elements, and a canvas's accessible nodes", async () => {
    const { bridge, mounted } = start<{ toggle(): void; heard(): string[] }>(Aria);
    await mounted.app.ready;
    const node = (suffix: string) => find(bridge.document!.root, item => item.id.endsWith(suffix))!;
    expect(node("top").aria).toEqual({ role: "banner" });
    expect(node("links").aria).toEqual({ role: "navigation", label: "Main" });
    expect(node("content").aria).toEqual({ role: "main" });
    expect(node("post").aria).toEqual({ role: "article" });
    // A header inside sectioning content and an unnamed section are no landmarks (HTML-AAM).
    expect(node("post-head").aria).toBeUndefined();
    expect(node("named").aria).toEqual({ role: "region", label: "Comments" });
    expect(node("plain").aria).toBeUndefined();
    expect(node("foot").aria).toEqual({ role: "contentinfo" });
    expect(node("status").aria).toEqual({ role: "status", live: "polite", atomic: true });
    expect(node("menu").aria).toEqual({ expanded: false, controls: ["list"] });
    expect(node("chart").aria!.nodes!.map(item => item.label)).toEqual(["January"]);
    mounted.component.toggle();
    await settle();
    const patched = bridge.commands.flatMap(command => command.type === "patch" ? command.nodes : []);
    expect(patched.filter(item => item.id.endsWith("menu")).map(item => item.aria?.expanded)).toEqual([true]);
    bridge.emit({ type: "accessibleAction", id: node("chart").id, node: "bar-1", action: "click" });
    await settle();
    expect(mounted.component.heard()).toEqual(["bar-1 click"]);
  });

  test("window keys, focus, element and window sizes, double clicks", async () => {
    const { bridge, mounted } = start<{ focusField(): void }>(Events);
    await mounted.app.ready;
    const patched = () => bridge.commands.flatMap(command => command.type === "patch" ? command.nodes : command.type === "mutate" ? command.mutations.flatMap(mutation => "node" in mutation ? [mutation.node] : []) : []);
    const latest = (suffix: string) => patched().filter(item => item.id.endsWith(suffix)).at(-1)?.text ?? textOf(find(bridge.document!.root, item => item.id.endsWith(suffix))!);
    expect(bridge.document!.keyboardEvents).toBe(true);
    expect(latest("inner")).toBe("400");
    const key = (key: string, id: string | null, extra: Partial<Record<"ctrlKey", boolean>> = {}) => bridge.emit({ type: "keyboard", phase: "down", id, key, code: key, repeat: false, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...extra });
    key("a", null);
    key("s", null, { ctrlKey: true });
    await settle();
    expect(latest("keys")).toBe("a Ctrl+s");
    // A key typed into the field: native names it as focused, so it gains focus first.
    const field = find(bridge.document!.root, item => item.id === "field")!;
    key("b", field.id);
    await settle();
    expect(latest("focused")).toBe("field");
    expect(latest("keys")).toBe("a Ctrl+s b");
    bridge.emit({ type: "blur", id: field.id });
    await settle();
    expect(latest("focused")).toBe("none");
    // Script focus moves native focus.
    bridge.commands.length = 0;
    mounted.component.focusField();
    await settle();
    expect(bridge.commands.some(command => command.type === "focus" && command.id === "field")).toBe(true);
    expect(latest("focused")).toBe("field");
    // bind:clientWidth asks native for the box's size.
    const box = find(bridge.document!.root, item => item.id === "box");
    const boxNode = box ?? patched().find(item => item.id === "box")!;
    expect(boxNode.reportSize).toBe(true);
    bridge.emit({ type: "size", id: "box", width: 321, height: 20 });
    await settle();
    expect(latest("width")).toBe("321");
    bridge.emit({ type: "size", id: bridge.document!.root.id, width: 640, height: 480 });
    await settle();
    expect(latest("inner")).toBe("640");
    bridge.emit({ type: "click", id: "clicker" });
    bridge.emit({ type: "click", id: "clicker" });
    await settle();
    expect(latest("clicks")).toBe("2/1");
  });

  test("ancestor and structural selectors restyle when the DOM around changes", async () => {
    const { bridge, mounted } = start<{ toggle(): void; prepend(): void }>(Themed);
    await mounted.app.ready;
    const patched = () => bridge.commands.flatMap(command => command.type === "patch" ? command.nodes : command.type === "mutate" ? command.mutations.flatMap(mutation => "node" in mutation ? [mutation.node] : []) : []);
    const current = (id: string) => patched().filter(node => node.id === id).at(-1) ?? find(bridge.document!.root, node => node.id === id)!;
    expect(current("label").style.foreground).toBe("#111111");
    expect(current("item-a").style.fontWeight).toBe(700);
    mounted.component.toggle();
    await settle();
    expect(current("label").style.foreground).toBe("#eeeeee");
    mounted.component.prepend();
    await settle();
    expect(current("item-z").style.fontWeight).toBe(700);
    expect(current("item-a").style.fontWeight).not.toBe(700);
  });

  test("transitions animate opacity and transforms, and outros remove on time", async () => {
    const { bridge, mounted } = start<{ toggle(): void }>(Transitions);
    await mounted.app.ready;
    const nodes = () => bridge.commands.flatMap(command => command.type === "patch" ? command.nodes : command.type === "mutate" ? command.mutations.flatMap(mutation => "node" in mutation ? [mutation.node] : []) : []);
    mounted.component.toggle();
    await new Promise(resolve => setTimeout(resolve, 60));
    const midway = nodes().filter(node => node.id === "faded").map(node => node.style.opacity).filter(value => value !== undefined) as number[];
    expect(midway.some(value => value > 0 && value < 1)).toBe(true);
    const flown = nodes().filter(node => node.id === "flown").map(node => (node.style.transform as { y?: number } | undefined)?.y).filter(value => value !== undefined) as number[];
    expect(flown.some(value => value > 0 && value < 20)).toBe(true);
    await new Promise(resolve => setTimeout(resolve, 150));
    await settle();
    bridge.commands.length = 0;
    mounted.component.toggle();
    await new Promise(resolve => setTimeout(resolve, 50));
    const removedEarly = bridge.commands.some(command => command.type === "mutate" && command.mutations.some(mutation => mutation.type === "remove" && mutation.id === "faded"));
    expect(removedEarly).toBe(false);
    await new Promise(resolve => setTimeout(resolve, 150));
    await settle();
    expect(bridge.commands.some(command => command.type === "mutate" && command.mutations.some(mutation => mutation.type === "remove" && mutation.id === "faded"))).toBe(true);
  });

  test("positions, mouse buttons, wheel, :has, ::before/::after, @keyframes, contenteditable, audio, drag and drop", async () => {
    const { bridge, mounted } = start<{ measure(): void; play(): void }>(Extras);
    await mounted.app.ready;
    const all = () => [bridge.document!.root, ...bridge.commands.flatMap(command => command.type === "patch" ? command.nodes : command.type === "mutate" ? command.mutations.flatMap(mutation => "node" in mutation ? [mutation.node] : []) : command.type === "update" ? [command.root] : [])];
    const current = (id: string) => { let found: NativeNode | undefined; for (const root of all()) { const node = find(root, item => item.id === id); if (node) found = node; } return found!; };
    const text = (id: string) => textOf(current(id));
    // getBoundingClientRect: the first read asks native for reports, the next one has them.
    mounted.component.measure();
    await settle();
    expect(current("box").reportSize).toBe(true);
    bridge.emit({ type: "size", id: "box", width: 100, height: 20, x: 12, y: 34, borderWidth: 102, borderHeight: 22 });
    mounted.component.measure();
    await settle();
    expect(text("rect")).toBe("12,34,102,22");
    const pointer = (phase: "down" | "up" | "wheel", extra: object) => bridge.emit({ type: "pointer", phase, id: "box", x: 15, y: 40, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...extra } as NativeEvent);
    pointer("down", { button: 2 });
    pointer("up", { button: 2 });
    pointer("wheel", { deltaY: 120 });
    await settle();
    expect(text("downs")).toBe("down2 up2");
    expect(text("wheel")).toBe("120");
    // Native reports a move inside the box; clientX is in the viewport, as getBoundingClientRect is,
    // so clientX - rect.left (a slider's hover position) is that offset.
    bridge.emit({ type: "pointerMove", id: "box", x: 30, y: 5 } as NativeEvent);
    await settle();
    expect(text("moved")).toBe("42,39,30");
    // Enter and leave follow native's per-element pointer reports, not its single hovered node:
    // a plain div under a full-window pressable still learns the pointer left (a seek bar's tooltip).
    expect(current("hov").reportPointer).toBe(true);
    bridge.emit({ type: "pointerMove", id: "hov", x: 3, y: 3 } as NativeEvent);
    bridge.emit({ type: "pointerMove", id: "hov", x: 4, y: 3 } as NativeEvent);
    bridge.emit({ type: "pointerLeave", id: "hov" } as NativeEvent);
    await settle();
    expect(text("hovers")).toBe("enter leave");
    // Structure: :has() on the list, generated content.
    const ul = mounted.target.querySelector("ul")!;
    expect(current("s" + ul._key).style.gap).toBe(9);
    expect(find(current("first"), node => node.style.width === 4 && node.style.height === 4)).toBeDefined();
    expect(text("tagged")).toContain("[New] ");
    // @keyframes animation runs on the spinner.
    await new Promise(resolve => setTimeout(resolve, 60));
    const opacities = all().flatMap(root => { const node = find(root, item => item.id === "spinner"); return node?.style.opacity !== undefined ? [node.style.opacity] : []; });
    expect(opacities.some(value => value > 0 && value < 1)).toBe(true);
    // contenteditable is a text area whose edits reach bind:textContent.
    expect(current("editor").kind).toBe("textarea");
    bridge.emit({ type: "change", id: "editor", value: "edited" });
    await settle();
    expect(text("text")).toBe("edited");
    // <audio>: play() goes to native; media events drive bind:paused/currentTime/duration.
    bridge.commands.length = 0;
    mounted.component.play();
    expect(bridge.commands.some(command => command.type === "media" && command.id === "player" && command.action === "play")).toBe(true);
    bridge.emit({ type: "media", id: "player", event: "loadedmetadata", duration: 180, time: 0, paused: true });
    bridge.emit({ type: "media", id: "player", event: "play", time: 0, paused: false, duration: 180 });
    bridge.emit({ type: "media", id: "player", event: "timeupdate", time: 42, paused: false, duration: 180 });
    await settle();
    expect(text("media")).toBe("playing 42 180");
    // HTML drag and drop between two elements.
    const dragNode = current("drag");
    expect(dragNode.draggable).toBe(true);
    expect(current("zone").dropTarget).toBe(true);
    bridge.emit({ type: "dragStart", id: "drag", x: 1, y: 1 });
    bridge.emit({ type: "dragMove", id: "drag", x: 5, y: 5, over: "zone" });
    bridge.emit({ type: "drop", id: "drag", target: "zone", x: 5, y: 5 });
    await settle();
    expect(text("dropped")).toBe("payload");
  });

  test("a reactive <title> retitles the window; <titlebar> replaces the native frame", async () => {
    const { bridge, mounted } = start<{ receive(): void }>(Titled);
    await mounted.app.ready;
    expect(bridge.document!.window.title).toBe("Inbox (0)");
    expect(bridge.document!.window.decorations).toBe(false);
    const bar = find(bridge.document!.root, node => node.id === "bar")!;
    expect(bar.kind).toBe("titlebar");
    expect(bar.dragRegion).toBe(true);
    expect(textOf(bar)).toContain("Inbox · 0");
    expect(find(bar, node => node.id === "custom-close")!.windowAction).toBe("close");
    expect(find(bridge.document!.root, node => node.id === "handle")!.dragRegion).toBe(true);
    mounted.component.receive();
    await settle();
    expect(bridge.commands.filter(command => command.type === "windowTitle")).toEqual([{ type: "windowTitle", title: "Inbox (1)" }]);
    expect(bridge.commands.some(command => command.type === "patch" && command.nodes.some(node => node.text === "Inbox · 1"))).toBe(true);

  });

  test("a <titlebar> without a title shows the <svelte:head> title", async () => {
    const { bridge, mounted } = start<{ bump(): void }>(HeadTitle);
    await mounted.app.ready;
    expect(textOf(find(bridge.document!.root, node => node.id === "plain-bar")!)).toContain("Count 0");
    mounted.component.bump();
    await settle();
    const shown = bridge.commands.flatMap(command => command.type === "patch" ? command.nodes.map(node => node.text) : command.type === "setNodes" ? command.nodes.map(set => set.text) : command.type === "mutate" ? command.mutations.flatMap(mutation => "node" in mutation ? [mutation.node.text] : []) : []); // setNodes: texts set in place
    expect(shown).toContain("Count 1");
    expect(bridge.commands.some(command => command.type === "windowTitle" && command.title === "Count 1")).toBe(true);
  });

  test("the TitleBar component and the titleBar window option", async () => {
    {
      const { bridge, mounted } = start<{ read(): void }>(ComponentBar);
      await mounted.app.ready;
      expect(bridge.document!.window.decorations).toBe(false);
      const bar = find(bridge.document!.root, node => node.kind === "titlebar")!;
      expect(textOf(bar)).toContain("2 unread");
      expect(find(bar, node => node.control?.label === "Maximize or restore window")).toBeUndefined();
      expect(find(bar, node => node.control?.label === "Close window")).toBeDefined();
      await cleanup?.(); cleanup = undefined;
    }
    const bridge = new FakeBridge();
    const mounted = mount<Record<string, any>, { bump(): void }>(Plain as never, { bridge, window: { width: 400, height: 300, titleBar: true } });
    cleanup = mounted.unmount;
    await mounted.app.ready;
    expect(bridge.document!.window.decorations).toBe(false);
    expect(textOf(find(bridge.document!.root, node => node.kind === "titlebar")!)).toContain("Plain 0");
    mounted.component.bump();
    await settle();
    const shown = bridge.commands.flatMap(command => command.type === "patch" ? command.nodes.map(node => node.text) : command.type === "setNodes" ? command.nodes.map(set => set.text) : command.type === "mutate" ? command.mutations.flatMap(mutation => "node" in mutation ? [mutation.node.text] : []) : []); // setNodes: texts set in place
    expect(shown).toContain("Plain 1");
    expect(bridge.commands.some(command => command.type === "windowTitle" && command.title === "Plain 1")).toBe(true);
  });

  test("phrasing children of a flex container are items; min()/max() widths are capped percentages", async () => {
    const bridge = new FakeBridge();
    const mounted = mount(FlexItems as never, { bridge });
    cleanup = mounted.unmount;
    await mounted.app.ready;
    const root = bridge.document!.root;
    const row = find(root, node => node.style?.display === "flex")!;
    expect(row.children?.map(child => child.id)).toEqual(expect.arrayContaining([expect.stringContaining("a"), expect.stringContaining("b")]));
    expect(row.children).toHaveLength(2);
    const paragraph = find(root, node => node.id?.includes("para"))!;
    expect(paragraph.children?.length ?? 0).toBeLessThanOrEqual(1);
    const box = find(root, node => node.id?.includes("box"))!;
    expect(box.style).toMatchObject({ width: "92%", maxWidth: 544, height: "50%", minHeight: 120 });
    // An inline-block in a block shrinks to its content; an em-sized icon follows the font size.
    const badge = find(root, node => node.id?.includes("badge"))!;
    expect(badge.style).toMatchObject({ alignSelf: "start" });
    expect("inline" in badge.style!).toBe(false);
    // A flex <p> with an icon and text keeps both on one line, aligned as its CSS says.
    const tip = find(root, node => node.id === "tip")!;
    expect(tip.style).toMatchObject({ wrap: false, align: "flex-start", direction: "row" });
    // A flex text element is a box centring its text.
    const num = find(root, node => node.id === "num")!;
    expect(num.kind).not.toBe("text");
    expect(num.style).toMatchObject({ width: 28, height: 28, align: "center", justify: "center", group: true, hover: { background: "#000000" } });
    expect(num.children?.[0]).toMatchObject({ kind: "text", text: "1", style: { fontSize: 12, foreground: "#ff0000", groupHover: { foreground: "#ffffff" } } });
    // Tailwind's display classes count as the element's display; its alignment classes stand.
    const chip = find(root, node => node.id === "chip")!;
    expect(chip.style).toMatchObject({ wrap: false, direction: "row", align: "center", gap: 6 });
    const cta = find(root, node => node.id === "cta")!;
    expect(cta.style).toMatchObject({ align: "center", justify: "center" });
    expect(cta.style!.height).not.toBe(36);
    // An inline icon's width="24" is 24 px; a CSS-styled button keeps its colours on hover.
    const back = find(root, node => node.id === "bk")!;
    expect(back.children?.[0]?.style).toMatchObject({ width: 24, height: 24 });
    expect(back.style?.hover?.background).toBeUndefined();
    expect(back.children?.[0]?.style?.foreground).toBe("currentColor");
    // A flex heading's empty accent span is a box of its own beside the text.
    const heading = find(root, node => node.id === "heading")!;
    expect(heading.kind).not.toBe("text");
    expect(find(heading, node => node.id === "accent")?.style).toMatchObject({ width: 6, height: 24 });
    expect(find(root, node => node.id === "fill")?.style?.radius).toBe(9999);
    const icon = find(root, node => node.id === "icon")!;
    expect(icon.style).toMatchObject({ width: 24, height: 24 });
  });

  test("a class on <html> restyles the page (`html.player .app`)", async () => {
    const bridge = new FakeBridge();
    const mounted = mount<Record<string, any>, { play(on: boolean): void }>(HtmlClass as never, { bridge });
    cleanup = mounted.unmount;
    await mounted.app.ready;
    const background = () => {
      const sent = bridge.commands.flatMap(command => command.type === "patch" ? command.nodes : command.type === "mutate" ? command.mutations.flatMap(mutation => "node" in mutation ? [mutation.node] : []) : []);
      const latest = [...sent].reverse().find(node => node.id === "app") ?? find(bridge.document!.root, node => node.id === "app");
      return latest?.style?.background;
    };
    expect(background()).toBe("#ff0000");
    const canvas = () => {
      const roots = bridge.commands.flatMap(command => command.type === "patch" ? command.nodes : []).filter(node => node.id === bridge.document!.root.id);
      return (roots.at(-1) ?? bridge.document!.root).style?.background;
    };
    expect(canvas()).toBe("#111111");
    mounted.component.play(true);
    await settle();
    expect(background()).toBe("#00000000");
    // The page's canvas follows <html> too: the window shows what is under it (a video surface).
    expect(canvas()).toBe("#00000000");
    mounted.component.play(false);
    await settle();
    expect(background()).toBe("#ff0000");
  });

  test("dir and CSS direction lay a subtree out right to left; logical properties follow it; <html dir> sets the page's", async () => {
    const bridge = new FakeBridge();
    const mounted = mount<Record<string, any>, { pageDirection(dir: string): void }>(Direction as never, { bridge });
    cleanup = async () => { await mounted.unmount(); documentInstance.documentElement.removeAttribute("dir"); };
    await mounted.app.ready;
    const latest = (id: string) => {
      const sent = bridge.commands.flatMap(command => command.type === "patch" ? command.nodes : command.type === "mutate" ? command.mutations.flatMap(mutation => "node" in mutation ? [mutation.node] : []) : []);
      return [...sent].reverse().find(node => node.id === id) ?? find(bridge.document!.root, node => node.id === id);
    };
    expect(latest("attr")?.style?.textDirection).toBe("rtl");
    expect(latest("attrChild")?.style?.textDirection).toBe("rtl");
    expect(latest("styledChild")?.style).toMatchObject({ textDirection: "rtl", margin: { right: 8 }, padding: { left: 4 } });
    expect(latest("plain")?.style?.textDirection).toBeUndefined();
    // `RTL` is `rtl`; `inherit` takes the parent's over an earlier `ltr`.
    expect(latest("upper")?.style?.textDirection).toBe("rtl");
    expect(latest("inherits")?.style?.textDirection).toBe("rtl");
    // Left to right, the later of `padding-left` and `padding-inline-start` sets the left, as in CSS.
    expect(latest("later")?.style?.padding).toEqual({ left: 8 });
    expect(latest("earlier")?.style?.padding).toEqual({ left: 16 });
    mounted.component.pageDirection("rtl");
    await settle();
    expect(latest("plain")?.style?.textDirection).toBe("rtl");
  });

  test("titleBar with a <TitleBar> in the component renders one bar", async () => {
    const bridge = new FakeBridge();
    const mounted = mount<Record<string, any>, { read(): void }>(ComponentBar as never, { bridge, window: { titleBar: true } });
    cleanup = mounted.unmount;
    await mounted.app.ready;
    const bars: NativeNode[] = [];
    const collect = (node: NativeNode) => { if (node.kind === "titlebar") bars.push(node); node.children.forEach(collect); };
    collect(bridge.document!.root);
    expect(bars).toHaveLength(1);
    expect(textOf(bars[0]!)).toContain("2 unread");
  });
  test("IntersectionObserver follows native boxes, scroll offsets, clipping and thresholds", async () => {
    const { bridge, mounted } = start(Visible);
    await mounted.app.ready;
    await settle();
    const seen = () => mounted.target.querySelector("#seen")!.textContent ?? "";
    const pane = find(bridge.document!.root, node => node.id === "pane")!;
    expect(pane.kind).toBe("scroll");
    const size = (id: string, y: number, height: number) => bridge.emit({ type: "size", id, width: 200, height, x: 0, y, borderWidth: 200, borderHeight: height } as NativeEvent);
    // Nothing is reported before native lays the targets out.
    expect(seen()).toBe("");
    size("pane", 0, 100); size("a", 0, 80); size("b", 80, 80);
    await settle();
    // a fits in the pane; b shows its top quarter.
    expect(seen()).toBe("a:100 b:25");
    // Scrolling the pane by 60 px: a keeps its bottom quarter, b is fully inside.
    bridge.emit({ type: "scroll", id: "pane", offset: 60, max: 60 } as NativeEvent);
    await settle();
    expect(seen()).toBe("a:100 b:25 a:25 b:100");
    expect(mounted.target.querySelector("#b")!.getBoundingClientRect().y).toBe(20);
    // A small window clips through the viewport too.
    bridge.emit({ type: "scroll", id: "pane", offset: 0, max: 60 } as NativeEvent);
    await settle();
    expect(seen().split(" ").slice(-2)).toEqual(["a:100", "b:25"]);
  });
  test("scrollTop, scrollTo and scrollHeight reach a native scroll area", async () => {
    const { bridge, mounted } = start(Visible);
    await mounted.app.ready;
    await settle();
    const pane = mounted.target.querySelector("#pane")!;
    bridge.emit({ type: "size", id: "pane", width: 200, height: 100, x: 0, y: 0, borderWidth: 200, borderHeight: 100 } as NativeEvent);
    bridge.emit({ type: "scroll", id: "pane", offset: 0, max: 60 } as NativeEvent);
    await settle();
    expect(pane.scrollHeight).toBe(160);
    // The chat idiom: native clamps to the end after the next layout; known reach clamps now.
    pane.scrollTop = pane.scrollHeight;
    await settle();
    expect(bridge.commands.at(-1)).toEqual({ type: "scrollTo", id: "pane", y: 160 });
    expect(pane.scrollTop).toBe(60);
    pane.scrollTo({ top: 10, behavior: "smooth" });
    await settle();
    expect(bridge.commands.at(-1)).toEqual({ type: "scrollTo", id: "pane", y: 10, smooth: true });
    pane.scrollBy(0, 5);
    await settle();
    expect(bridge.commands.at(-1)).toEqual({ type: "scrollTo", id: "pane", x: 0, y: 15 });
  });
  test("scrollIntoView scrolls the native scroll area around the element until it shows", async () => {
    const bridge = new SyncBridge();
    const mounted = mount<Record<string, any>, Record<string, never>>(Visible as any, { bridge, window: { title: "Svelte", width: 400, height: 300 } });
    cleanup = mounted.unmount;
    await mounted.app.ready;
    await settle();
    Object.assign(bridge.boxes, {
      pane: { width: 200, height: 100, x: 0, y: 0, borderWidth: 200, borderHeight: 100, scrollX: 0, scrollY: 0, scrollMaxX: 0, scrollMaxY: 60 },
      a: { width: 200, height: 80, x: 0, y: 0, borderWidth: 200, borderHeight: 80 },
      b: { width: 200, height: 80, x: 0, y: 80, borderWidth: 200, borderHeight: 80 },
    });
    bridge.commands = [];
    mounted.target.querySelector("#a")!.scrollIntoView({ block: "nearest" });
    expect(bridge.commands.filter(command => command.type === "scrollTo")).toEqual([]);
    // b's top at the pane's top is past the pane's reach: it stops at the end.
    mounted.target.querySelector("#b")!.scrollIntoView();
    mounted.target.querySelector("#b")!.scrollIntoView({ block: "end", behavior: "smooth" });
    expect(bridge.commands.filter(command => command.type === "scrollTo")).toEqual([
      { type: "scrollTo", id: "pane", y: 60 },
      { type: "scrollTo", id: "pane", y: 60, smooth: true },
    ]);
  });
  test("layout reads are synchronous: onMount and right after a change", async () => {
    const bridge = new SyncBridge();
    bridge.boxes.measured = { width: 200, height: 20, x: 0, y: 0, borderWidth: 200, borderHeight: 20 };
    const mounted = mount<Record<string, any>, { grow(): number }>(Rich as any, { bridge, window: { title: "Svelte", width: 400, height: 300 } });
    cleanup = mounted.unmount;
    await mounted.app.ready;
    await settle();
    // onMount ran once the window existed: its read was answered, not 0.
    expect(mounted.target.querySelector("#width")!.textContent).toBe("200");
    // A read after a change renders it first, then asks native.
    bridge.boxes.measured = { ...bridge.boxes.measured, width: 190, borderWidth: 210 };
    bridge.commands = [];
    expect(mounted.component.grow()).toBe(210);
    const types = bridge.commands.map(command => command.type);
    expect(types.indexOf("layout")).toBeGreaterThan(types.findIndex(type => type === "patch" || type === "mutate"));
    // No change since: the next read costs nothing.
    bridge.commands = [];
    expect(mounted.target.querySelector("#measured")!.getBoundingClientRect().width).toBe(210);
    expect(bridge.commands.length).toBe(0);
  });

  test("under Tarve's title bar the page is the viewport: its size and client rects start below the bar", async () => {
    const bridge = new SyncBridge();
    bridge.boxes.measured = { width: 200, height: 20, x: 10, y: 140, borderWidth: 200, borderHeight: 20 };
    const mounted = mount(Rich as any, { bridge, window: { title: "Svelte", width: 400, height: 300, titleBar: true } });
    cleanup = mounted.unmount;
    await mounted.app.ready;
    const root = bridge.document!.root;
    const viewport = root.children!.find(node => node.kind !== "titlebar")!;
    bridge.boxes[viewport.id] = { width: 400, height: 260, x: 0, y: 40, borderWidth: 400, borderHeight: 260 };
    bridge.emit({ type: "size", id: viewport.id, width: 400, height: 260 });
    await settle();
    expect(windowInstance.innerHeight).toBe(260);
    expect(mounted.target.querySelector("#measured")!.getBoundingClientRect().y).toBe(100);
  });

  test("contenteditable is rich text: styled runs, edits in place, selection and execCommand", async () => {
    const bridge = new SyncBridge();
    const mounted = mount<Record<string, any>, { format(command: string): boolean; active(command: string): boolean; selected(): string }>(Rich as any, { bridge, window: { title: "Svelte", width: 400, height: 300 } });
    cleanup = mounted.unmount;
    await mounted.app.ready;
    await settle();
    const all = () => [bridge.document!.root, ...bridge.commands.flatMap(command => command.type === "patch" ? command.nodes : command.type === "mutate" ? command.mutations.flatMap(mutation => "node" in mutation ? [mutation.node] : []) : command.type === "update" ? [command.root] : [])];
    const rich = () => { let found: NativeNode | undefined; for (const root of all()) { const node = find(root, item => item.id === "rich"); if (node) found = node; } return found!; };
    const html = () => mounted.target.querySelector("#html")!.textContent;
    expect(rich().kind).toBe("textarea");
    expect(rich().value).toBe("plain bold end");
    expect(rich().runs).toEqual([{ start: 6, end: 10, style: { fontWeight: 700 } }]);
    // Typing at the end of the bold word stays bold, in the DOM too.
    bridge.emit({ type: "change", id: "rich", value: "plain bolder end" });
    await settle();
    expect(html()).toBe("plain <b>bolder</b> end");
    expect(rich().runs).toEqual([{ start: 6, end: 12, style: { fontWeight: 700 } }]);
    // Enter inserts a line break; Backspace removes it.
    bridge.emit({ type: "change", id: "rich", value: "plain bolder\n end" });
    await settle();
    expect(html()).toBe("plain <b>bolder<br></b> end");
    bridge.emit({ type: "change", id: "rich", value: "plain bolder end" });
    await settle();
    expect(html()).toBe("plain <b>bolder</b> end");
    // Focus follows native focus into the editor, and its keys go to it.
    bridge.emit({ type: "keyboard", phase: "down", id: "rich", key: "x", code: "KeyX", repeat: false, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false });
    expect(documentInstance.activeElement?.getAttribute("id")).toBe("rich");
    // The native selection drives Selection and execCommand.
    bridge.selection = { target: "rich", anchor: 0, focus: 5 };
    expect(mounted.component.selected()).toBe("plain");
    expect(mounted.component.active("bold")).toBe(false);
    expect(mounted.component.format("italic")).toBe(true);
    await settle();
    expect(html()).toBe("<i>plain</i> <b>bolder</b> end");
    expect(mounted.component.active("italic")).toBe(true);
    expect(rich().runs).toEqual([{ start: 0, end: 5, style: { fontStyle: "italic" } }, { start: 6, end: 12, style: { fontWeight: 700 } }]);
    // Toggling again removes it.
    mounted.component.format("italic");
    await settle();
    expect(html()).toBe("plain <b>bolder</b> end");
    // Bold over part of a bold word: that part is no longer bold.
    bridge.selection = { target: "rich", anchor: 6, focus: 9 };
    mounted.component.format("bold");
    await settle();
    expect(html()).toBe('plain <b><span style="font-weight: 400;">bol</span>der</b> end');
    expect(rich().runs).toEqual([{ start: 6, end: 9, style: { fontWeight: 400 } }, { start: 9, end: 12, style: { fontWeight: 700 } }]);
    // And back: the override goes away.
    mounted.component.format("bold");
    await settle();
    expect(html()).toBe("plain <b>bolder</b> end");
    expect(rich().runs).toEqual([{ start: 6, end: 12, style: { fontWeight: 700 } }]);
    expect(mounted.target.querySelector("#inputs")!.textContent).toBe("insertText insertLineBreak deleteContentBackward formatItalic formatItalic formatBold formatBold");
  });
  test("<video> plays through the platform decoder: fit, controls, videoWidth and bind:videoWidth", async () => {
    const { bridge, mounted } = start<{ size(): number[] }>(VideoFixture);
    await mounted.app.ready;
    await settle();
    const node = find(bridge.document!.root, item => item.id === "clip")!;
    expect(node.kind).toBe("video");
    expect((node as { fit?: string }).fit).toBe("cover");
    expect(find(bridge.document!.root, item => item.id === "clip-play")).toBeDefined();
    const load = bridge.commands.find(command => command.type === "media" && command.action === "load");
    expect(load).toMatchObject({ id: "clip", src: "clip.mp4", muted: true, kind: "video" });
    expect(bridge.commands.some(command => command.type === "media" && command.action === "play")).toBe(true);
    bridge.emit({ type: "media", id: "clip", event: "loadedmetadata", time: 0, duration: 4, paused: true, videoWidth: 640, videoHeight: 360 } as NativeEvent);
    await settle();
    expect(mounted.component.size()).toEqual([640, 360]);
    expect(mounted.target.querySelector("#size")!.textContent).toBe("640x360 1");
  });
  test("<video> end fires pause once, whether or not the engine sent pause first", async () => {
    const { bridge, mounted } = start<{ size(): number[] }>(VideoFixture);
    await mounted.app.ready;
    await settle();
    const video = mounted.target.querySelector("video") as unknown as { paused: boolean; ended: boolean; addEventListener(type: string, listener: () => void): void };
    const seen: string[] = [];
    for (const type of ["pause", "ended"]) video.addEventListener(type, () => seen.push(type));
    const send = (event: string, paused: boolean) => bridge.emit({ type: "media", id: "clip", event, time: 4, duration: 4, paused } as NativeEvent);
    send("play", false);
    send("pause", true);
    send("ended", true);
    await settle();
    expect(seen).toEqual(["pause", "ended"]);
    seen.length = 0;
    send("play", false);
    send("ended", true);
    await settle();
    expect(seen).toEqual(["pause", "ended"]);
    expect(video.paused).toBe(true);
    expect(video.ended).toBe(true);
  });
});
