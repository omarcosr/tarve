import { expect, test } from "bun:test";
import type { NativeCommand, NativeEvent, SceneDocument } from "../protocol";
import { createApp } from "../app";
import type { NativeBridge } from "../bridge";
import { Button, Input, Window } from "../components";

class RecordingBridge implements NativeBridge {
  readonly sent: NativeCommand[] = [];
  private listener?: (event: NativeEvent) => void;
  start(_: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.listener = onEvent;
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void { this.sent.push(command); }
  join(): void {}
  /** An input native holds its frame for (`held` on its last event), taken by native `age` ms ago. */
  emitHeld(event: NativeEvent, age = 0): void { this.listener?.({ ...event, held: true, heldAt: Date.now() - age }); }
}

const EMPTY_PATCH: NativeCommand = { type: "patch", nodes: [] };

/** Resolves once `check` holds, failing after a second. */
async function until(check: () => boolean): Promise<void> {
  const deadline = performance.now() + 1000;
  while (!check()) {
    if (performance.now() > deadline) throw new Error("timed out");
    await Bun.sleep(1);
  }
}

// Native waits for the app's answer to a click or key before drawing; without one it waited
// out its whole hold whenever the handlers changed nothing (typing a value the field already shows).
test("a held input whose handlers change nothing is answered with an empty patch", async () => {
  let query = "";
  const bridge = new RecordingBridge();
  const app = createApp(() => (
    <Window>
      <Button id="noop" onClick={() => {}}>Same</Button>
      <Input id="search" value={query} onChange={value => { query = value; }} />
    </Window>
  ), { bridge });
  await app.ready;
  bridge.sent.length = 0;
  bridge.emitHeld({ type: "click", id: "noop" });
  await Bun.sleep(0);
  expect(bridge.sent).toEqual([EMPTY_PATCH]);
  bridge.sent.length = 0;
  bridge.emitHeld({ type: "change", id: "search", value: "a" });
  await Bun.sleep(0);
  expect(bridge.sent).toEqual([EMPTY_PATCH]);
  app.close();
});

// The empty patch went out once the handler's synchronous part and microtasks had run, so an
// `async` handler's later update showed a frame after the release.
test("a held input whose handler returns a promise is answered when it settles", async () => {
  let count = 0;
  let finish!: (change: boolean) => void;
  const bridge = new RecordingBridge();
  const app = createApp(() => (
    <Window>
      <Button id="load" onClick={async () => {
        if (await new Promise<boolean>(resolve => { finish = resolve; })) count++;
        app.update();
      }}>{String(count)}</Button>
    </Window>
  ), { bridge });
  await app.ready;
  bridge.sent.length = 0;
  bridge.emitHeld({ type: "click", id: "load" });
  await Bun.sleep(0);
  expect(bridge.sent).toEqual([]);
  finish(true);
  await Bun.sleep(0);
  expect(bridge.sent.length).toBeGreaterThan(0);
  expect(bridge.sent).not.toContainEqual(EMPTY_PATCH);

  bridge.sent.length = 0;
  bridge.emitHeld({ type: "click", id: "load" });
  await Bun.sleep(0);
  finish(false);
  await Bun.sleep(0);
  expect(bridge.sent).toEqual([EMPTY_PATCH]);
  app.close();
});

// Waiting for a slow promise (a save) held the release until native's whole 33 ms hold ran out,
// where without an answer it drew after 10 ms.
test("a slow promise of a held input's handler lets the release draw, and its update follows", async () => {
  let saved = false;
  let finish!: () => void;
  const bridge = new RecordingBridge();
  const app = createApp(() => (
    <Window>
      <Button id="save" onClick={async () => {
        await new Promise<void>(resolve => { finish = resolve; });
        saved = true;
        app.update();
      }}>{saved ? "Saved" : "Save"}</Button>
    </Window>
  ), { bridge });
  await app.ready;
  bridge.sent.length = 0;
  const clicked = performance.now();
  bridge.emitHeld({ type: "click", id: "save" });
  await Bun.sleep(0);
  expect(bridge.sent).toEqual([]);
  await until(() => bridge.sent.length > 0);
  expect(performance.now() - clicked).toBeLessThan(33);
  expect(bridge.sent).toEqual([EMPTY_PATCH]);
  finish();
  await until(() => bridge.sent.length > 1);
  expect(JSON.stringify(bridge.sent.slice(1))).toContain("Saved");
  app.close();
});

test("a held input's promise is waited for from when native took the input", async () => {
  const bridge = new RecordingBridge();
  const app = createApp(() => (
    <Window>
      <Button id="save" onClick={() => new Promise<void>(() => {})}>Save</Button>
    </Window>
  ), { bridge });
  await app.ready;
  bridge.sent.length = 0;
  // JS took the input late (its thread was busy): the wait is already over.
  bridge.emitHeld({ type: "click", id: "save" }, 12);
  await Bun.sleep(0);
  expect(bridge.sent).toEqual([EMPTY_PATCH]);
  app.close();
});

// The wait's timer could fire a fraction of a ms before its deadline (fractional `heldAt`);
// the answer then never went out and native waited out its whole hold.
test("a held input with a never-settling promise is always answered within native's hold", async () => {
  const bridge = new RecordingBridge();
  const app = createApp(() => (
    <Window>
      <Button id="save" onClick={() => new Promise<void>(() => {})}>Save</Button>
    </Window>
  ), { bridge });
  await app.ready;
  for (let click = 0; click < 30; click++) {
    bridge.sent.length = 0;
    const clicked = performance.now();
    bridge.emitHeld({ type: "click", id: "save" }, 2.5);
    await until(() => bridge.sent.length > 0);
    expect(performance.now() - clicked).toBeLessThan(33);
    expect(bridge.sent).toEqual([EMPTY_PATCH]);
  }
  app.close();
});

test("a held input answered by an update gets no empty patch after it", async () => {
  let count = 0;
  const bridge = new RecordingBridge();
  const app = createApp(() => (
    <Window>
      <Button id="add" onClick={() => { count++; }}>{String(count)}</Button>
    </Window>
  ), { bridge });
  await app.ready;
  bridge.sent.length = 0;
  bridge.emitHeld({ type: "click", id: "add" });
  await Bun.sleep(0);
  expect(bridge.sent.length).toBeGreaterThan(0);
  expect(bridge.sent).not.toContainEqual(EMPTY_PATCH);
  app.close();
});

// The answer counted the updates sent from after the handlers ran, so the one `app.flush()` sent
// in the handler did not count and an empty patch followed it, which could end a later input's hold.
test("a held input whose handler renders at once with app.flush() gets no empty patch after it", async () => {
  let count = 0;
  const bridge = new RecordingBridge();
  const app = createApp(() => (
    <Window>
      <Button id="add" onClick={() => { count++; app.update(); app.flush(); }}>{String(count)}</Button>
    </Window>
  ), { bridge });
  await app.ready;
  bridge.sent.length = 0;
  bridge.emitHeld({ type: "click", id: "add" });
  await Bun.sleep(0);
  expect(JSON.stringify(bridge.sent)).toContain('"1"');
  expect(bridge.sent).not.toContainEqual(EMPTY_PATCH);
  app.close();
});
