// A field's value sent as the app's answer to the user's edits carries native's count of them
// (`edits` of a `change`, back as `seenEdits`), so that native keeps what was typed after the edit
// the app answered (typed-ahead-native.test.ts runs it against the library); a value of the app's
// own carries none and wins, and a library older than the count gets none.
import { expect, test } from "bun:test";
import type { NativeCommand, NativeEvent, NativeNode, SceneDocument } from "../protocol";
import { createApp } from "../app";
import type { NativeBridge } from "../bridge";
import { Button, Input, Text, TextArea, View, Window } from "../components";
import { store } from "../store";

class FieldBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  private listener?: (event: NativeEvent) => void;
  start(_: SceneDocument, onEvent: (event: NativeEvent) => void): void { this.listener = onEvent; onEvent({ type: "ready" }); }
  send(command: NativeCommand): void { this.commands.push(command); }
  join(): void {}
  emit(event: NativeEvent): void { this.listener?.(event); }
  /** The value and count node `id` went out with since the last call, if it did: in the node, or beside a whole tree. */
  sent(id: string): { value?: string; seenEdits?: number; seenEditsById?: number } | undefined {
    let found: NativeNode | undefined;
    let beside: number | undefined;
    const look = (node: NativeNode): void => {
      if (node.id === id) found = node;
      for (const child of node.children ?? []) look(child);
    };
    for (const command of this.commands.splice(0)) {
      if (command.type === "patch") command.nodes.forEach(look);
      else if (command.type === "update") {
        look(command.root);
        beside = command.seenEditsById?.[id];
      } else if (command.type === "mutate") for (const mutation of command.mutations) if (mutation.type === "patch" || mutation.type === "create") look(mutation.node);
    }
    return found && {
      value: found.value,
      ...(found.seenEdits !== undefined ? { seenEdits: found.seenEdits } : {}),
      ...(beside !== undefined ? { seenEditsById: beside } : {}),
    };
  }
}
const tick = () => new Promise(resolve => setTimeout(resolve, 0));

test("an answer to an edit carries its count; a reset carries none", async () => {
  const state = store({ text: "" });
  const bridge = new FieldBridge();
  const app = createApp(() => <Window>
    <Input id="field" value={state.text} onChange={next => { state.text = next.toUpperCase(); }} />
    <Button id="reset" onClick={() => { state.text = ""; }}>Reset</Button>
  </Window>, { bridge });
  await app.ready;
  bridge.emit({ type: "change", id: "field", value: "abc", edits: 3 });
  await tick();
  expect(bridge.sent("field")).toEqual({ value: "ABC", seenEdits: 3 });
  bridge.emit({ type: "change", id: "field", value: "ABCd", edits: 4 });
  await tick();
  expect(bridge.sent("field")).toEqual({ value: "ABCD", seenEdits: 4 });
  bridge.emit({ type: "click", id: "reset" });
  await tick();
  expect(bridge.sent("field")).toEqual({ value: "" });
  app.close();
});

test("a refusal, and the shown value sent again with another prop, carry the count seen", async () => {
  const state = store({ notes: "", typed: false });
  const bridge = new FieldBridge();
  const app = createApp(() => <Window>
    <Input id="fixed" value="fixed" onChange={() => {}} />
    <TextArea id="notes" value={state.notes} placeholder={state.typed ? "typed" : "empty"} onChange={next => { state.notes = next; state.typed = true; }} />
  </Window>, { bridge });
  await app.ready;
  bridge.emit({ type: "change", id: "fixed", value: "fixedx", edits: 1 });
  await tick();
  expect(bridge.sent("fixed")).toEqual({ value: "fixed", seenEdits: 1 });
  bridge.emit({ type: "change", id: "notes", value: "ab", edits: 2 });
  await tick();
  expect(bridge.sent("notes")).toEqual({ value: "ab", seenEdits: 2 });
  app.close();
});

test("a change from a library without counts sends none back", async () => {
  const state = store({ text: "" });
  const bridge = new FieldBridge();
  const app = createApp(() => <Window><Input id="field" value={state.text} onChange={next => { state.text = next.toUpperCase(); }} /></Window>, { bridge });
  await app.ready;
  bridge.emit({ type: "change", id: "field", value: "ab" });
  await tick();
  expect(bridge.sent("field")).toEqual({ value: "AB" });
  app.close();
});

test("a whole tree goes as compiled, the count of the field in it beside it", async () => {
  const state = store({ text: "", swap: false });
  const bridge = new FieldBridge();
  const app = createApp(() => <Window>
    {state.swap ? <Text id="badge">new</Text> : <View id="badge" />}
    <Input id="field" value={state.text} onChange={next => { state.text = next.toUpperCase(); state.swap = true; }} />
    <Input id="other" value="other" onChange={() => {}} />
  </Window>, { bridge });
  await app.ready;
  bridge.emit({ type: "change", id: "field", value: "a", edits: 1 });
  await tick();
  const update = bridge.commands.find(command => command.type === "update");
  expect(update && "seenEditsById" in update && update.seenEditsById).toEqual({ field: 1 });
  expect(bridge.sent("field")).toEqual({ value: "A", seenEditsById: 1 });
  app.close();
});

test("a field's count goes with it: one made again starts without", async () => {
  const state = store({ text: "", shown: true });
  const bridge = new FieldBridge();
  const app = createApp(() => <Window>
    {state.shown ? <Input id="field" value={state.text} placeholder={state.text.length ? "typed" : "empty"} onChange={next => { state.text = next; }} /> : null}
    <Button id="toggle" onClick={() => { state.shown = !state.shown; }}>Toggle</Button>
  </Window>, { bridge });
  await app.ready;
  bridge.emit({ type: "change", id: "field", value: "a", edits: 1 });
  await tick();
  expect(bridge.sent("field")).toEqual({ value: "a", seenEdits: 1 });
  bridge.emit({ type: "click", id: "toggle" });
  await tick();
  bridge.emit({ type: "click", id: "toggle" });
  await tick();
  expect(bridge.sent("field")).toEqual({ value: "a" });
  app.close();
});
