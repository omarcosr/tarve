import { describe, expect, test } from "bun:test";
import type { NativeCommand, NativeEvent, SceneDocument } from "./protocol";
import { createApp, render, type AppErrorEvent, type ReportErrorOptions } from "./app";
import type { NativeBridge } from "./bridge";
import { Image, Text, Window } from "./components";

class FakeBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  beforeReady: NativeEvent[] = [];
  private listener?: (event: NativeEvent) => void;
  start(_document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.listener = onEvent;
    for (const event of this.beforeReady) onEvent(event);
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void { this.commands.push(command); }
  join(): void {}
  emit(event: NativeEvent): void { this.listener?.(event); }
}

describe("app errors from native element events", () => {
  test("an image failure is the app's error only when the image has no onError", async () => {
    const bridge = new FakeBridge();
    const errors: AppErrorEvent[] = [];
    const heard: string[] = [];
    const app = createApp(() => (
      <Window>
        <Image id="handled" src="https://example.com/a.png" fallbackSrc="b.png" width={10} height={10} onError={event => heard.push(event.message)} />
        <Image id="bare" src="https://example.com/c.png" width={10} height={10} />
      </Window>
    ), { bridge, onError: event => errors.push(event) });
    await app.ready;
    bridge.emit({ type: "imageError", id: "handled", src: "https://example.com/a.png", message: "http status: 404" });
    await Bun.sleep(0);
    expect(heard).toEqual(["http status: 404"]);
    expect(errors).toEqual([]);
    bridge.emit({ type: "imageError", id: "bare", src: "https://example.com/c.png", message: "http status: 404" });
    await Bun.sleep(0);
    expect(errors.map(event => [event.source, event.event, event.targetId, event.error.message])).toEqual([["native", "imageError", "bare", "Image 'https://example.com/c.png': http status: 404"]]);
    app.close();
  });
});

describe("native errors before ready", () => {
  test("a non-fatal error (window finish) is reported and ready still resolves", async () => {
    const bridge = new FakeBridge();
    bridge.beforeReady = [{ type: "error", message: "Custom window chrome: DwmSetWindowAttribute(corner) failed: 0x80004005", fatal: false }];
    const errors: AppErrorEvent[] = [];
    const app = createApp(() => <Window frameless><Text>hi</Text></Window>, { bridge, onError: event => errors.push(event) });
    await app.ready;
    expect(errors.map(event => [event.source, event.event, event.error.message])).toEqual([["native", "error", "Custom window chrome: DwmSetWindowAttribute(corner) failed: 0x80004005"]]);
    bridge.emit({ type: "closed" });
    await app.closed;
  });

  test("a fatal error still fails ready", async () => {
    const bridge = new FakeBridge();
    bridge.beforeReady = [{ type: "error", message: "no GPU adapter" }];
    const app = createApp(() => <Window><Text>hi</Text></Window>, { bridge, onError: () => {} });
    await expect(app.ready).rejects.toThrow("no GPU adapter");
    bridge.emit({ type: "closed" });
    await app.closed;
  });
});

describe("native errors after ready", () => {
  test("a fatal error ends the app with that error; render() throws it", async () => {
    const bridge = new FakeBridge();
    const errors: AppErrorEvent[] = [];
    const rendering = render(() => <Window><Text>hi</Text></Window>, { bridge, onError: event => errors.push(event) });
    await Bun.sleep(0);
    bridge.emit({ type: "error", message: "GPU device lost", fatal: true });
    bridge.emit({ type: "closed" });
    await expect(rendering).rejects.toThrow("GPU device lost");
    expect(errors.map(event => [event.source, event.event, event.error.message])).toEqual([["native", "error", "GPU device lost"]]);
  });

  test("a plain error is reported and a normal close leaves no error", async () => {
    const bridge = new FakeBridge();
    const errors: AppErrorEvent[] = [];
    const app = createApp(() => <Window><Text>hi</Text></Window>, { bridge, onError: event => errors.push(event) });
    await app.ready;
    bridge.emit({ type: "error", message: "window icon: bad png" });
    bridge.emit({ type: "closed" });
    await app.closed;
    expect(app.error).toBeUndefined();
    expect(errors.map(event => event.error.message)).toEqual(["window icon: bad png"]);
  });
});

describe("errors nothing caught", () => {
  test("with onError the app takes the process's unhandled rejections and uncaught exceptions until it closes", async () => {
    const bridge = new FakeBridge();
    const errors: AppErrorEvent[] = [];
    const before = [process.listenerCount("unhandledRejection"), process.listenerCount("uncaughtException")];
    const app = createApp(() => <Window><Text>hi</Text></Window>, { bridge, onError: event => errors.push(event) });
    await app.ready;
    expect(process.listenerCount("unhandledRejection")).toBe(before[0]! + 1);
    process.emit("unhandledRejection", new Error("lost promise"), Promise.resolve());
    process.emit("uncaughtException", new Error("thrown in a timer"), "uncaughtException");
    expect(errors.map(event => [event.source, event.event, event.error.message])).toEqual([
      ["process", "unhandledRejection", "lost promise"],
      ["process", "uncaughtException", "thrown in a timer"],
    ]);
    bridge.emit({ type: "closed" });
    await app.closed;
    expect([process.listenerCount("unhandledRejection"), process.listenerCount("uncaughtException")]).toEqual(before);
  });

  test("without onError the process keeps its own behaviour", async () => {
    const bridge = new FakeBridge();
    const before = process.listenerCount("unhandledRejection");
    const app = createApp(() => <Window><Text>hi</Text></Window>, { bridge });
    await app.ready;
    expect(process.listenerCount("unhandledRejection")).toBe(before);
    bridge.emit({ type: "closed" });
    await app.closed;
  });
});

describe("app.reportError", () => {
  test("onError hears it as source \"app\", or \"listener\" when given, with the event given", async () => {
    const bridge = new FakeBridge();
    const errors: AppErrorEvent[] = [];
    const app = createApp(() => <Window><Text>hi</Text></Window>, { bridge, onError: event => errors.push(event) });
    await app.ready;
    app.reportError(new Error("disk full"), { event: "update-ui:saveSettings" });
    app.reportError("a listener broke", { source: "listener", event: "updates" });
    app.reportError(new Error("plain"), { source: "app" });
    expect(errors.map(event => [event.source, event.event, event.error.message])).toEqual([
      ["app", "update-ui:saveSettings", "disk full"],
      ["listener", "updates", "a listener broke"],
      ["app", undefined, "plain"],
    ]);
    bridge.emit({ type: "closed" });
    await app.closed;
  });

  test("any other source throws a TypeError and reaches neither onError nor the dev error overlay", async () => {
    const bridge = new FakeBridge();
    const errors: AppErrorEvent[] = [];
    let failure = "";
    const app = createApp(() => {
      if (failure) throw new Error(failure);
      return <Window><Text>fine</Text></Window>;
    }, { bridge, dev: true, onError: event => errors.push(event) });
    await app.ready;
    failure = "a render bug";
    app.update();
    app.flush();
    app.flush();
    expect(JSON.stringify(bridge.commands.at(-1))).toContain("a render bug");
    for (const source of ["render", "native", "process", "startup", "event-handler", null]) {
      const options = { source } as unknown as ReportErrorOptions;
      expect(() => app.reportError(new Error(`claims to be ${source}`), options)).toThrow(TypeError);
    }
    app.reportError(new Error("a listener broke"), { source: "listener" });
    app.flush();
    expect(JSON.stringify(bridge.commands.at(-1))).toContain("a listener broke");
    expect(errors.map(event => [event.source, event.error.message])).toEqual([
      ["render", "a render bug"],
      ["listener", "a listener broke"],
    ]);
    app.close();
  });

  test("without onError it is logged as the app's own errors are", async () => {
    const bridge = new FakeBridge();
    const app = createApp(() => <Window><Text>hi</Text></Window>, { bridge });
    await app.ready;
    const logged: unknown[][] = [];
    const log = console.error;
    console.error = (...args: unknown[]) => { logged.push(args); };
    try {
      app.reportError(new Error("disk full"), { event: "update-ui:saveSettings" });
    } finally {
      console.error = log;
    }
    expect(logged.map(([label, error]) => [label, (error as Error).message])).toEqual([["[tarve] app:update-ui:saveSettings", "disk full"]]);
    bridge.emit({ type: "closed" });
    await app.closed;
  });
});
