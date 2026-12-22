import { expect, test } from "bun:test";
import type { NativeCommand, NativeEvent, SceneDocument } from "../protocol";
import { createApp } from "../app";
import type { NativeBridge } from "../bridge";
import { Modal } from "../components/modal";
import { Input, Pressable, Text, TextArea, View, Window } from "../components";
import { Surface } from "../surface";
import { compileTree } from "../reconciler";
import { Combobox } from "../popups";
import { store } from "../store";

class FocusBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  private listener?: (event: NativeEvent) => void;
  start(_: SceneDocument, onEvent: (event: NativeEvent) => void): void { this.listener = onEvent; onEvent({ type: "ready" }); }
  send(command: NativeCommand): void { this.commands.push(command); }
  join(): void {}
  emit(event: NativeEvent): void { this.listener?.(event); }
}
const tick = () => new Promise(resolve => setTimeout(resolve, 0));

test("app.blur clears focus, optionally only from one node", async () => {
  const bridge = new FocusBridge();
  const app = createApp(() => <Window><Input id="search" /></Window>, { bridge });
  await app.ready;
  app.blur();
  app.blur("search");
  await tick();
  expect(bridge.commands.filter(command => command.type === "blur")).toEqual([{ type: "blur" }, { type: "blur", id: "search" }]);
  app.close();
});

test("app.navigateFocus sends its action and refuses one the protocol has not", async () => {
  const bridge = new FocusBridge();
  const app = createApp(() => <Window><Input id="search" /></Window>, { bridge });
  await app.ready;
  app.navigateFocus("down");
  app.navigateFocus("activate");
  expect(() => app.navigateFocus("sideways" as never)).toThrow("unknown action sideways");
  await tick();
  expect(bridge.commands.filter(command => command.type === "navigateFocus")).toEqual([{ type: "navigateFocus", action: "down" }, { type: "navigateFocus", action: "activate" }]);
  app.close();
});

// A store write queues its render only once the store notifies, so the focus went out before
// the field it adds and native, which had no such node, ignored it.
test("app.focus right after the store write that adds a field reaches the field", async () => {
  const state = store({ editing: false });
  const nodes = new Set<string>();
  const collect = (value: unknown): void => {
    if (Array.isArray(value)) { for (const item of value) collect(item); return; }
    if (!value || typeof value !== "object") return;
    const node = value as { id?: unknown; kind?: unknown };
    if (typeof node.id === "string" && typeof node.kind === "string") nodes.add(node.id);
    for (const item of Object.values(value)) collect(item);
  };
  const focused: boolean[] = [];
  const bridge = new class extends FocusBridge {
    override start(document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
      collect(document.root);
      super.start(document, onEvent);
    }
    override send(command: NativeCommand): void {
      super.send(command);
      if (command.type === "focus") focused.push(nodes.has(command.id));
      else collect(JSON.parse(JSON.stringify(command)));
    }
  }();
  const app = createApp(() => (
    <Window>
      <Pressable id="edit" onClick={() => { state.editing = true; app.focus("name"); }}><Text>Edit</Text></Pressable>
      {state.editing ? <Input id="name" /> : null}
    </Window>
  ), { bridge });
  await app.ready;
  bridge.emit({ type: "click", id: "edit" });
  await tick();
  expect(focused).toEqual([true]);
  app.close();
});

/** Native as the calls reach it, in order: focus, selections, typed text and the scroll a focus makes. */
class OrderedNative extends FocusBridge {
  focused: string | undefined;
  readonly selections = new Map<string, { start: number; end: number }>();
  readonly typed: [string | undefined, string][] = [];
  override send(command: NativeCommand): void {
    super.send(command);
    if (command.type === "focus") this.focused = command.id;
    else if (command.type === "setSelection") this.selections.set(command.id, { start: command.start, end: command.end });
    else if (command.type === "input" && command.action === "text") this.typed.push([this.focused, command.text ?? ""]);
  }
  requestSync(command: NativeCommand & { requestId: string }): NativeEvent | undefined {
    if (command.type === "selection") {
      const range = this.selections.get(command.id ?? "") ?? { start: 0, end: 0 };
      return { type: "selection", requestId: command.requestId, target: command.id ?? null, anchor: range.start, focus: range.end, ...range };
    }
    // Focusing "far" scrolls the list to show it.
    if (command.type === "layout") {
      return { type: "layout", requestId: command.requestId, boxes: { list: { x: 0, y: 0, width: 100, height: 50, borderWidth: 100, borderHeight: 50, scrollX: 0, scrollY: this.focused === "far" ? 200 : 0 } } };
    }
    return undefined;
  }
}

// After an unrelated store write, a selection or focus waited for the write's render while a read
// or a typed key made after it went out at once: native answered, and typed, as before them.
test("selection, focus, typed text and layout after a store write reach native in the order made", async () => {
  const state = store({ saved: 0 });
  const bridge = new OrderedNative();
  const app = createApp(() => (
    <Window>
      <Text>{`saved ${state.saved}`}</Text>
      <Input id="field" />
      <View id="list" style={{ height: 50 }}><Input id="far" /></View>
    </Window>
  ), { bridge, debug: true });
  await app.ready;
  state.saved = 1;
  const field = app.textField("field");
  field.setSelectionRange(1, 3);
  const selected = field.selection();
  state.saved = 2;
  app.focus("field");
  app.debug({ type: "input", action: "text", text: "a" });
  state.saved = 3;
  app.focus("far");
  const scrolled = app.layout(["list"])?.list?.scrollY;
  expect({ selected, typed: bridge.typed, scrolled }).toEqual({ selected: { start: 1, end: 3, direction: "none" }, typed: [["field", "a"]], scrolled: 200 });
  app.close();
});

test("app.focus asks native not to scroll only with preventScroll", async () => {
  const bridge = new FocusBridge();
  const app = createApp(() => <Window><Input id="search" /></Window>, { bridge });
  await app.ready;
  app.focus("search");
  app.focus("search", { preventScroll: true });
  app.focus("search", { preventScroll: false });
  await tick();
  expect(bridge.commands.filter(command => command.type === "focus")).toEqual([
    { type: "focus", id: "search" }, { type: "focus", id: "search", preventScroll: true }, { type: "focus", id: "search" },
  ]);
  app.close();
});

test("onFocusEnter and onFocusLeave of a View, div or fieldset get the nodes either side of the move", async () => {
  const bridge = new FocusBridge();
  const calls: unknown[] = [];
  const handlers = (name: string) => ({
    onFocusEnter: (event: unknown) => calls.push([name, "enter", event]),
    onFocusLeave: (event: unknown) => calls.push([name, "leave", event]),
  });
  const app = createApp(() => (
    <Window>
      <View id="form" {...handlers("view")}><Input id="name" /></View>
      <div id="box" {...handlers("div")}><input id="note" /></div>
      <fieldset id="set" {...handlers("fieldset")}><input id="email" /></fieldset>
    </Window>
  ), { bridge });
  await app.ready;
  bridge.emit({ type: "focusEnter", id: "form", target: "name", relatedTarget: null });
  bridge.emit({ type: "focusLeave", id: "form", target: "name", relatedTarget: "note" });
  bridge.emit({ type: "focusEnter", id: "box", target: "note", relatedTarget: "name" });
  bridge.emit({ type: "focusLeave", id: "set", target: "email", relatedTarget: null });
  expect(calls).toEqual([
    ["view", "enter", { target: "name", relatedTarget: null }],
    ["view", "leave", { target: "name", relatedTarget: "note" }],
    ["div", "enter", { target: "note", relatedTarget: "name" }],
    ["fieldset", "leave", { target: "email", relatedTarget: null }],
  ]);
  app.close();
});

test("only a node with onFocusEnter or onFocusLeave asks native for focus enter and leave", () => {
  const tree = compileTree(<Window>
    <View id="enter" onFocusEnter={() => {}} />
    <View id="leave" onFocusLeave={() => {}} />
    <View id="plain" />
  </Window>);
  expect(tree.nodes.get("enter")!.reportFocusWithin).toBe(true);
  expect(tree.nodes.get("leave")!.reportFocusWithin).toBe(true);
  expect(tree.nodes.get("plain")!.reportFocusWithin).toBeUndefined();
});

test("Input and TextArea get onFocus, onBlur, onKeyDown and their own onEscape", async () => {
  const bridge = new FocusBridge();
  const calls: string[] = [];
  const app = createApp(() => (
    <Window>
      <Modal open title="Edit" onOpenChange={() => calls.push("dialog closed")}>
        <Input id="name" onFocus={() => calls.push("focus")} onBlur={() => calls.push("blur")}
          onEscape={() => calls.push("field escape")} onKeyDown={key => calls.push(`key ${key}`)} />
        <TextArea id="note" onFocus={() => calls.push("note focus")} />
      </Modal>
    </Window>
  ), { bridge });
  await app.ready;
  bridge.emit({ type: "focus", id: "name" });
  bridge.emit({ type: "key", id: "name", key: "Enter" });
  bridge.emit({ type: "escape", target: "name" });
  bridge.emit({ type: "blur", id: "name" });
  bridge.emit({ type: "focus", id: "note" });
  // Escape elsewhere (the note has no onEscape) closes the overlay, not via the field's handler.
  bridge.emit({ type: "escape", target: "note" });
  expect(calls).toEqual(["focus", "key Enter", "field escape", "blur", "note focus", "dialog closed"]);
  app.close();
});

test("onKeyDown on fields and focusable surfaces asks native for keys; focusable and keepFocus compile", () => {
  const tree = compileTree(<Window>
    <Input id="field" onKeyDown={() => {}} />
    <Input id="quiet" />
    <Surface id="terminal" focusable onKeyDown={() => {}} />
    <View id="box" focusable />
    <Pressable id="bold" keepFocus onKeyDown={() => {}}><Text>B</Text></Pressable>
  </Window>);
  expect(tree.nodes.get("field")!.reportKeys).toBe(true);
  expect(tree.nodes.get("quiet")!.reportKeys).toBeUndefined();
  expect(tree.nodes.get("terminal")).toMatchObject({ focusTarget: true, reportKeys: true });
  expect(tree.nodes.get("box")!.focusTarget).toBe(true);
  // A Pressable's onKeyDown keeps its role keys; it is a control, not a focus target.
  expect(tree.nodes.get("bold")).toMatchObject({ keepFocus: true });
  expect(tree.nodes.get("bold")!.focusTarget).toBeUndefined();
  expect(tree.nodes.get("bold")!.reportKeys).toBeUndefined();
});

test("autoFocus focuses a focusable surface or view, not a plain one", () => {
  const tree = compileTree(<Window>
    <Surface id="terminal" focusable autoFocus />
    <View id="plain" autoFocus />
  </Window>);
  expect(tree.autoFocus).toEqual(["terminal"]);
});

test("choosing a Combobox option gives focus back to its trigger once the popup closes", async () => {
  const bridge = new FocusBridge();
  let open = true;
  let value: string | undefined;
  const app = createApp(() => (
    <Window>
      <Combobox id="fruit" open={open} query="" value={value} options={[{ value: "a", label: "Apple" }]}
        onOpenChange={next => { open = next; }} onValueChange={next => { value = next; }} />
    </Window>
  ), { bridge });
  await app.ready;
  bridge.emit({ type: "click", id: "fruit-option-a" });
  await tick();
  expect(value).toBe("a");
  const patch = bridge.commands.findLastIndex(command => command.type !== "focus");
  const focus = bridge.commands.findIndex(command => command.type === "focus");
  expect(bridge.commands.filter(command => command.type === "focus")).toEqual([{ type: "focus", id: "fruit-trigger" }]);
  expect(focus).toBeGreaterThan(patch);
  app.close();
});

test("a Combobox focus request dies with a render that throws, not moving focus on a later commit", async () => {
  const bridge = new FocusBridge();
  const errors: string[] = [];
  let open = true;
  let value: string | undefined;
  let failNext = false;
  let other = 0;
  const app = createApp(() => {
    if (failNext) {
      failNext = false;
      throw new Error("render failed");
    }
    return (
      <Window>
        <Combobox id="fruit" open={open} query="" value={value} options={[{ value: "a", label: "Apple" }]}
          onOpenChange={next => { open = next; }} onValueChange={next => { value = next; failNext = true; }} />
        <Pressable id="other" onClick={() => { other++; }}><Text>{`Other ${other}`}</Text></Pressable>
      </Window>
    );
  }, { bridge, onError: event => errors.push(String((event.error as Error).message)) });
  await app.ready;
  bridge.emit({ type: "click", id: "fruit-option-a" });
  await tick();
  expect(errors).toEqual(["render failed"]);
  const before = bridge.commands.length;
  bridge.emit({ type: "click", id: "other" });
  await tick();
  expect(other).toBe(1);
  expect(bridge.commands.length).toBeGreaterThan(before);
  expect(errors).toEqual(["render failed"]);
  expect(bridge.commands.filter(command => command.type === "focus")).toEqual([]);
  app.close();
});
