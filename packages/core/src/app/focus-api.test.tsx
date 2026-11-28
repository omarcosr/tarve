import { expect, test } from "bun:test";
import type { NativeCommand, NativeEvent, SceneDocument } from "../protocol";
import { createApp } from "../app";
import type { NativeBridge } from "../bridge";
import { Modal } from "../components/modal";
import { Input, Pressable, Text, TextArea, View, Window } from "../components";
import { Surface } from "../surface";
import { compileTree } from "../reconciler";
import { Combobox } from "../popups";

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
