import { describe, expect, test } from "bun:test";
import type { LayoutBox, NativeCommand, NativeEvent, SceneDocument } from "./protocol";
import { createApp, type AppErrorEvent } from "./app";
import type { NativeBridge } from "./bridge";
import { Button, Column, Input, Scroll, Text, Window } from "./components";
import type { Child } from "./jsx-runtime";
import { ErrorBoundary, closestProps, component, expose, onMount, rerender } from "./lifecycle";
import { memo } from "./memo";
import { createRef, type ElementHandle, type Ref, type RefProp } from "./refs";
import { effect, onCleanup, signal } from "./signal";

class FakeBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  document?: SceneDocument;
  boxes: Record<string, LayoutBox> = {};
  private listener?: (event: NativeEvent) => void;
  start(document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.document = document;
    this.listener = onEvent;
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void { this.commands.push(command); }
  join(): void {}
  emit(event: NativeEvent): void { this.listener?.(event); }
  requestSync(command: NativeCommand & { requestId: string }): NativeEvent | undefined {
    if (command.type !== "layout") return undefined;
    const boxes: Record<string, LayoutBox> = {};
    for (const id of command.ids) if (this.boxes[id]) boxes[id] = this.boxes[id]!;
    return { type: "layout", requestId: command.requestId, boxes };
  }
}

const flush = () => new Promise(resolve => setTimeout(resolve, 0));
/** Every text the start document and the commands since gave a node, in order. */
const texts = (bridge: FakeBridge, since = 0): string[] => {
  const found: string[] = [];
  const visit = (value: unknown): void => {
    if (Array.isArray(value)) { for (const item of value) visit(item); return; }
    if (!value || typeof value !== "object") return;
    const record = value as Record<string, unknown>;
    if (typeof record.id === "string" && typeof record.text === "string") found.push(record.text);
    for (const item of Object.values(record)) visit(item);
  };
  if (since === 0) visit(JSON.parse(JSON.stringify(bridge.document)));
  for (const command of bridge.commands.slice(since)) visit(JSON.parse(JSON.stringify(command)));
  return found;
};
/** The text each node shows now: the last one the start document or a command since gave it. */
const shownTexts = (bridge: FakeBridge): Record<string, string> => {
  const shown: Record<string, string> = {};
  const visit = (value: unknown): void => {
    if (Array.isArray(value)) { for (const item of value) visit(item); return; }
    if (!value || typeof value !== "object") return;
    const record = value as Record<string, unknown>;
    if (typeof record.id === "string" && typeof record.text === "string") shown[record.id] = record.text;
    for (const item of Object.values(record)) visit(item);
  };
  visit(JSON.parse(JSON.stringify(bridge.document)));
  for (const command of bridge.commands) visit(JSON.parse(JSON.stringify(command)));
  return shown;
};
const message = (error: unknown) => error instanceof Error ? error.message : String(error);

/** A component that logs its setup, mount and cleanups. */
const Logged = component((props: { name: string; log: string[]; children?: Child }) => {
  const { name, log } = props;
  log.push(`setup ${name}`);
  onMount(() => {
    log.push(`mount ${name}`);
    return () => log.push(`unmount ${name}`);
  });
  onCleanup(() => log.push(`cleanup ${name}`));
  return current => <Column>{current.children ?? <Text>{current.name}</Text>}</Column>;
});

describe("component lifecycle", () => {
  test("children mount before their parent and clean up before it, siblings in order, cleanups last registered first", async () => {
    const bridge = new FakeBridge();
    const log: string[] = [];
    let show = true;
    const app = createApp(() => <Window>{show
      ? <Logged name="parent" log={log}><Logged name="a" log={log} /><Logged name="b" log={log} /></Logged>
      : <Text>gone</Text>}</Window>, { bridge });
    await app.ready;
    expect(log).toEqual(["setup parent", "setup a", "setup b", "mount a", "mount b", "mount parent"]);
    log.length = 0;
    app.update();
    await flush();
    expect(log).toEqual([]);
    show = false;
    app.update();
    await flush();
    expect(log).toEqual(["unmount a", "cleanup a", "unmount b", "cleanup b", "unmount parent", "cleanup parent"]);
    app.close();
  });

  test("a component replaced by another at its place cleans up before the new one mounts", async () => {
    const bridge = new FakeBridge();
    const log: string[] = [];
    const Other = component((props: { log: string[] }) => {
      props.log.push("setup other");
      onMount(() => { props.log.push("mount other"); });
      return () => <Text>other</Text>;
    });
    let first = true;
    const app = createApp(() => <Window>{first ? <Logged name="first" log={log} /> : <Other log={log} />}</Window>, { bridge });
    await app.ready;
    log.length = 0;
    first = false;
    app.update();
    await flush();
    expect(log).toEqual(["setup other", "unmount first", "cleanup first", "mount other"]);
    app.close();
  });

  test("keyed children keep their instances when they move; only the removed ones clean up", async () => {
    const bridge = new FakeBridge();
    const log: string[] = [];
    let names = ["a", "b", "c"];
    const app = createApp(() => <Window><Column id="list">{names.map(name => <Logged key={name} name={name} log={log} />)}</Column></Window>, { bridge });
    await app.ready;
    log.length = 0;
    names = ["c", "a", "b"];
    app.update();
    await flush();
    expect(log).toEqual([]);
    names = ["c", "d", "a"];
    app.update();
    await flush();
    expect(log).toEqual(["setup d", "unmount b", "cleanup b", "mount d"]);
    app.close();
  });

  test("closing the app cleans up every component", async () => {
    const bridge = new FakeBridge();
    const log: string[] = [];
    const app = createApp(() => <Window><Logged name="outer" log={log}><Logged name="inner" log={log} /></Logged></Window>, { bridge });
    await app.ready;
    log.length = 0;
    bridge.emit({ type: "closed" });
    await app.closed;
    expect(log).toEqual(["unmount inner", "cleanup inner", "unmount outer", "cleanup outer"]);
  });

  test("effects a component creates run until it is removed, their cleanups with it", async () => {
    const bridge = new FakeBridge();
    const count = signal(0);
    const log: string[] = [];
    const Watcher = component(() => {
      effect(() => {
        const seen = count.value;
        log.push(`effect ${seen}`);
        return () => log.push(`effect cleanup ${seen}`);
      });
      return () => <Text>watching</Text>;
    });
    let show = true;
    const app = createApp(() => <Window>{show ? <Watcher /> : null}</Window>, { bridge });
    await app.ready;
    count.value = 1;
    show = false;
    app.update();
    await flush();
    count.value = 2;
    expect(log).toEqual(["effect 0", "effect cleanup 0", "effect 1", "effect cleanup 1"]);
    app.close();
  });

  test("setup runs once; the render it returns runs with the current props", async () => {
    const bridge = new FakeBridge();
    let setups = 0;
    const Label = component((initial: { text: string }) => {
      setups++;
      const first = initial.text;
      return props => <Text id="label">{`${first} → ${props.text}`}</Text>;
    });
    let text = "one";
    const app = createApp(() => <Window><Label text={text} /></Window>, { bridge });
    await app.ready;
    const before = bridge.commands.length;
    text = "two";
    app.update();
    await flush();
    expect(setups).toBe(1);
    expect(texts(bridge, before)).toContain("one → two");
    app.close();
  });

  test("closestProps reads the nearest instance of a component around the one rendering, and none past a throw a boundary caught", async () => {
    const bridge = new FakeBridge();
    const Theme = component((_: { tone: string; children?: Child }) => props => props.children ?? null);
    const Says = component((_: { id: string }) => props => <Text id={props.id}>{closestProps(Theme)?.tone ?? "none"}</Text>);
    function Plain({ id }: { id: string }) { return <Text id={id}>{closestProps(Theme)?.tone ?? "none"}</Text>; }
    function Bomb(): never { throw new Error("boom"); }
    const app = createApp(() => <Window>
      <Theme tone="dark">
        <Column><Says id="inner" /><Plain id="plain" /></Column>
        <Theme tone="light"><Says id="nested" /></Theme>
      </Theme>
      <ErrorBoundary fallback={<Says id="fallback" />}>
        <Theme tone="dark"><Bomb /></Theme>
      </ErrorBoundary>
      <Says id="after" />
    </Window>, { bridge });
    await app.ready;
    expect(texts(bridge)).toEqual(["dark", "dark", "light", "none", "none"]);
    app.close();
  });

  test("closestProps reads the instance's props as they are when the reader renders: a memo reused as it is keeps what it read", async () => {
    const bridge = new FakeBridge();
    const Theme = component((_: { tone: string; children?: Child }) => props => props.children ?? null);
    const Says = component((_: { id: string }) => props => <Text id={props.id}>{closestProps(Theme)?.tone ?? "none"}</Text>);
    const Inner = memo(({ id }: { id: string; label: string }) => <Column><Says id={id} /></Column>);
    const state = { tone: "dark", label: "a" };
    const app = createApp(() => <Window>
      <Theme tone={state.tone}><Says id="direct" /><Inner id="memo" label={state.label} /></Theme>
    </Window>, { bridge });
    await app.ready;
    const render = async (change: Partial<typeof state>) => {
      Object.assign(state, change);
      app.update();
      await flush();
      const shown = shownTexts(bridge);
      return [shown.direct, shown.memo];
    };
    expect(await render({ tone: "light" })).toEqual(["light", "dark"]);
    expect(await render({ label: "b" })).toEqual(["light", "light"]);
    app.close();
  });

  test("rerender renders its instance again in the next render, in the memos holding it alone, once however many calls; removed, it does nothing", async () => {
    const bridge = new FakeBridge();
    const values: Record<string, string> = { nested: "a", other: "a" };
    const refresh: Record<string, () => void> = {};
    const renders: Record<string, number> = { nested: 0, other: 0 };
    const Reads = component(({ id }: { id: string }) => {
      refresh[id] = rerender();
      return () => { renders[id]!++; return <Text id={id}>{values[id]}</Text>; };
    });
    let outer = 0;
    const Inner = memo(({ id }: { id: string }) => <Column><Reads id={id} /></Column>);
    const Outer = memo(() => { outer++; return <Column><Inner id="nested" /></Column>; });
    const state = { shown: true };
    let views = 0;
    const app = createApp(() => { views++; return <Window>{state.shown ? <Outer /> : null}<Inner id="other" /></Window>; }, { bridge });
    await app.ready;
    values.nested = values.other = "b";
    refresh.nested!();
    refresh.nested!();
    refresh.nested!();
    await flush();
    expect([views, outer, renders.nested, renders.other]).toEqual([2, 2, 2, 1]);
    expect([shownTexts(bridge).nested, shownTexts(bridge).other]).toEqual(["b", "a"]);
    app.update();
    await flush();
    expect([views, outer, renders.nested, renders.other]).toEqual([3, 2, 2, 1]);
    state.shown = false;
    app.update();
    await flush();
    refresh.nested!();
    await flush();
    expect(views).toBe(4);
    app.close();
  });

  test("rerender while a render compiles: an instance it has not reached renders as it is now; one it rendered renders again after it commits, the first render's too", async () => {
    const bridge = new FakeBridge();
    const values: Record<string, string> = { before: "a", after: "a" };
    const refresh: Record<string, () => void> = {};
    const renders: Record<string, number> = { before: 0, after: 0 };
    const Reads = component(({ id }: { id: string }) => {
      refresh[id] = rerender();
      return () => { renders[id]!++; return <Text id={id}>{values[id]}</Text>; };
    });
    const Cell = memo(({ id }: { id: string }) => <Column><Reads id={id} /></Column>);
    const state = { write: "b" };
    function Writer() {
      if (state.write !== values.before) {
        values.before = values.after = state.write;
        refresh.before?.();
        refresh.after?.();
      }
      return null;
    }
    let views = 0;
    const app = createApp(() => { views++; return <Window><Cell id="before" /><Writer /><Cell id="after" /></Window>; }, { bridge });
    await app.ready;
    await flush();
    expect([views, renders.before, renders.after]).toEqual([2, 2, 1]);
    expect([shownTexts(bridge).before, shownTexts(bridge).after]).toEqual(["b", "b"]);
    state.write = "c";
    app.update();
    await flush();
    await flush();
    expect([views, renders.before, renders.after]).toEqual([4, 3, 2]);
    expect([shownTexts(bridge).before, shownTexts(bridge).after]).toEqual(["c", "c"]);
    app.close();
  });

  test("rerender of an instance whose render a throw no boundary catches abandons: the next render still renders it again", async () => {
    const bridge = new FakeBridge();
    let value = "a";
    let refresh!: () => void;
    const Reads = component(() => {
      refresh = rerender();
      return () => <Text id="reads">{value}</Text>;
    });
    const state = { fail: false };
    function MaybeThrow() {
      if (state.fail) throw new Error("boom");
      return null;
    }
    const Cell = memo(() => <Column><Reads /><MaybeThrow /></Column>);
    const errors: string[] = [];
    const app = createApp(() => <Window><Cell /></Window>, { bridge, onError: (event: AppErrorEvent) => { errors.push(message(event.error)); } });
    await app.ready;
    value = "b";
    state.fail = true;
    refresh();
    await flush();
    expect(errors).toEqual(["boom"]);
    expect(shownTexts(bridge).reads).toBe("a");
    state.fail = false;
    app.update();
    await flush();
    expect(shownTexts(bridge).reads).toBe("b");
    app.close();
  });

  test("rerender asked while a render a throw no boundary catches is undone waits for the next render: undoing it renders nothing", async () => {
    const bridge = new FakeBridge();
    let value = "a";
    let refresh!: () => void;
    const Reads = component(() => {
      refresh = rerender();
      return () => <Text id="reads">{value}</Text>;
    });
    // Made by the render that throws: undoing it asks Reads to render again.
    const Undone = component(() => {
      onCleanup(() => refresh());
      return () => null;
    });
    const state = { fail: false };
    function MaybeThrow() {
      if (state.fail) throw new Error("boom");
      return null;
    }
    const Cell = memo(() => <Column><Reads /></Column>);
    const errors: string[] = [];
    let views = 0;
    const app = createApp(() => {
      // A render loop ends here.
      if (++views > 50) state.fail = false;
      return <Window><Cell />{state.fail ? <Undone /> : null}<MaybeThrow /></Window>;
    }, { bridge, onError: (event: AppErrorEvent) => { errors.push(message(event.error)); } });
    await app.ready;
    value = "b";
    state.fail = true;
    app.update();
    await flush();
    expect([views, errors.length]).toEqual([2, 1]);
    expect(shownTexts(bridge).reads).toBe("a");
    state.fail = false;
    app.update();
    await flush();
    expect(shownTexts(bridge).reads).toBe("b");
    app.close();
  });

  test("rerender outside a component's setup throws", () => {
    expect(() => rerender()).toThrow("rerender must be called while a component sets up");
  });

  test("onMount outside a component's setup throws", () => {
    expect(() => onMount(() => {})).toThrow("onMount must be called while a component sets up");
  });
});

describe("refs", () => {
  test("object and callback refs get the node's handle on mount, keep it across renders and lose it on removal", async () => {
    const bridge = new FakeBridge();
    const field = createRef();
    const calls: (ElementHandle | null)[] = [];
    const onLabel = (handle: ElementHandle | null) => { calls.push(handle); };
    let show = true;
    let label = "a";
    const app = createApp(() => <Window>
      {show ? <Input id="name" ref={field} /> : null}
      <Text id="label" ref={onLabel}>{label}</Text>
    </Window>, { bridge });
    await app.ready;
    const handle = field.current;
    expect(handle?.id).toBe("name");
    expect(calls.map(call => call?.id)).toEqual(["label"]);
    label = "b";
    app.update();
    await flush();
    expect(field.current).toBe(handle);
    expect(calls).toHaveLength(1);
    show = false;
    app.update();
    await flush();
    expect(field.current).toBeNull();
    expect(calls).toHaveLength(1);
    bridge.emit({ type: "closed" });
    await app.closed;
    expect(calls.map(call => call?.id ?? null)).toEqual(["label", null]);
  });

  test("another callback is another ref: the old one gets null and the new one the handle", async () => {
    const bridge = new FakeBridge();
    const calls: string[] = [];
    const first = (handle: ElementHandle | null) => { calls.push(`first ${handle?.id ?? null}`); };
    const second = (handle: ElementHandle | null) => { calls.push(`second ${handle?.id ?? null}`); };
    let ref = first;
    let label = "a";
    const app = createApp(() => <Window><Text id="label" ref={ref}>{label}</Text></Window>, { bridge });
    await app.ready;
    label = "b";
    app.update();
    await flush();
    expect(calls).toEqual(["first label"]);
    ref = second;
    app.update();
    await flush();
    label = "c";
    app.update();
    await flush();
    expect(calls).toEqual(["first label", "first null", "second label"]);
    app.close();
  });

  test("a handle drives the node: focus, blur, measure and scrollIntoView", async () => {
    const bridge = new FakeBridge();
    const field = createRef();
    const row = createRef();
    const app = createApp(() => <Window>
      <Input id="name" ref={field} />
      <Scroll id="list" style={{ height: 100 }}><Column><Text id="row" ref={row}>far down</Text></Column></Scroll>
    </Window>, { bridge });
    await app.ready;
    bridge.commands.length = 0;
    field.current!.focus();
    field.current!.blur();
    expect(bridge.commands).toEqual([{ type: "focus", id: "name" }, { type: "blur", id: "name" }]);
    bridge.boxes = {
      list: { x: 0, y: 0, width: 200, height: 100, borderWidth: 200, borderHeight: 100, scrollY: 0, scrollMaxY: 900 },
      row: { x: 0, y: 500, width: 200, height: 20, borderWidth: 200, borderHeight: 20 },
    };
    expect(row.current!.measure()).toEqual(bridge.boxes.row!);
    bridge.commands.length = 0;
    row.current!.scrollIntoView();
    row.current!.scrollIntoView({ block: "center" });
    row.current!.scrollIntoView({ block: "nearest", smooth: true });
    expect(bridge.commands).toEqual([
      { type: "scrollTo", id: "list", y: 500 },
      { type: "scrollTo", id: "list", y: 460 },
      { type: "scrollTo", id: "list", y: 420, smooth: true },
    ]);
    // Layout boxes are unscrolled: an area scrolled 300 down shows the row at 200, and puts it at its top at 500.
    bridge.boxes.list!.scrollY = 300;
    bridge.commands.length = 0;
    row.current!.scrollIntoView();
    expect(bridge.commands).toEqual([{ type: "scrollTo", id: "list", y: 500 }]);
    // Already showing: nothing scrolls.
    bridge.boxes.list!.scrollY = 0;
    bridge.boxes.row = { x: 0, y: 40, width: 200, height: 20, borderWidth: 200, borderHeight: 20 };
    bridge.commands.length = 0;
    row.current!.scrollIntoView({ block: "nearest" });
    app.scrollIntoView("row", { block: "nearest" });
    expect(bridge.commands).toEqual([]);
    app.close();
  });

  test("refs are set before onMount runs; a ref prop forwards through plain components, and expose hands over a component's own handle", async () => {
    const bridge = new FakeBridge();
    interface CounterHandle { increment(): void }
    const count = signal(0);
    const mounted: (string | undefined)[] = [];
    const Counter = component((props: { ref?: RefProp<CounterHandle> }) => {
      const label = createRef();
      let seenInMount: string | undefined;
      onMount(() => { seenInMount = label.current?.id; });
      expose(props.ref, { increment: () => { count.value++; } });
      onCleanup(() => { mounted.push(seenInMount); });
      return () => <Text id="count" ref={label}>{count}</Text>;
    });
    function NameField(props: { ref?: RefProp }) {
      return <Column><Input id="inner" ref={props.ref} /></Column>;
    }
    const counter: Ref<CounterHandle> = createRef<CounterHandle>();
    const field = createRef();
    let show = true;
    const app = createApp(() => <Window>{show ? <Counter ref={counter} /> : null}<NameField ref={field} /></Window>, { bridge });
    await app.ready;
    expect(field.current?.id).toBe("inner");
    counter.current!.increment();
    expect(count.value).toBe(1);
    show = false;
    app.update();
    await flush();
    expect(counter.current).toBeNull();
    expect(mounted).toEqual(["count"]);
    app.close();
  });
});

describe("ErrorBoundary", () => {
  function Bomb(props: { broken: () => boolean }) {
    if (props.broken()) throw new Error("boom");
    return <Text>fine</Text>;
  }

  test("shows its fallback for children that throw while rendering; the rest of the app keeps rendering; reset renders them again", async () => {
    const bridge = new FakeBridge();
    let broken = true;
    let outside = "outside 1";
    let reset: (() => void) | undefined;
    const caught: string[] = [];
    const errors: AppErrorEvent[] = [];
    const log: string[] = [];
    const app = createApp(() => <Window>
      <Text id="outside">{outside}</Text>
      <ErrorBoundary onError={error => caught.push(message(error))} fallback={(error, retry) => { reset = retry; return <Text>failed: {message(error)}</Text>; }}>
        <Logged name="before" log={log} />
        <Bomb broken={() => broken} />
      </ErrorBoundary>
    </Window>, { bridge, onError: event => errors.push(event) });
    await app.ready;
    expect(texts(bridge)).toContain("failed: boom");
    expect(texts(bridge)).not.toContain("fine");
    expect(caught).toEqual(["boom"]);
    // What rendered before the error never mounts: its setup's cleanups run.
    expect(log).toEqual(["setup before", "cleanup before"]);
    let since = bridge.commands.length;
    outside = "outside 2";
    app.update();
    await flush();
    expect(texts(bridge, since)).toContain("outside 2");
    expect(caught).toEqual(["boom"]);
    broken = false;
    since = bridge.commands.length;
    reset!();
    await flush();
    expect(texts(bridge, since)).toContain("fine");
    expect(log.slice(2)).toEqual(["setup before", "mount before"]);
    expect(errors).toEqual([]);
    app.close();
  });

  test("an error in a fallback goes to the boundary around it", async () => {
    const bridge = new FakeBridge();
    const app = createApp(() => <Window>
      <ErrorBoundary fallback={error => <Text>outer: {message(error)}</Text>}>
        <Text>sibling</Text>
        <ErrorBoundary fallback={() => { throw new Error("fallback failed"); }}>
          <Bomb broken={() => true} />
        </ErrorBoundary>
      </ErrorBoundary>
    </Window>, { bridge });
    await app.ready;
    expect(texts(bridge)).toContain("outer: fallback failed");
    expect(texts(bridge)).not.toContain("sibling");
    app.close();
  });

  test("the nearest boundary catches; the outer one keeps its children", async () => {
    const bridge = new FakeBridge();
    const app = createApp(() => <Window>
      <ErrorBoundary fallback={error => <Text>outer: {message(error)}</Text>}>
        <Text>sibling</Text>
        <ErrorBoundary fallback={error => <Text>inner: {message(error)}</Text>}>
          <Bomb broken={() => true} />
        </ErrorBoundary>
      </ErrorBoundary>
    </Window>, { bridge });
    await app.ready;
    expect(texts(bridge)).toContain("inner: boom");
    expect(texts(bridge)).toContain("sibling");
    app.close();
  });

  test("catches errors of its children's effects and onMount after they mounted, and removes them", async () => {
    const bridge = new FakeBridge();
    const value = signal(1);
    const log: string[] = [];
    const Watcher = component(() => {
      effect(() => { if (value.value > 1) throw new Error("too big"); });
      onCleanup(() => log.push("watcher cleanup"));
      return () => <Text>watching</Text>;
    });
    const BadMount = component(() => {
      onMount(() => { throw new Error("mount failed"); });
      return () => <Text>mounting</Text>;
    });
    let mountTwice = false;
    const errors: AppErrorEvent[] = [];
    const app = createApp(() => <Window>
      <ErrorBoundary fallback={error => <Text>first: {message(error)}</Text>}><Watcher /></ErrorBoundary>
      <ErrorBoundary fallback={error => <Text>second: {message(error)}</Text>}>{mountTwice ? <BadMount /> : <Text>quiet</Text>}</ErrorBoundary>
    </Window>, { bridge, onError: event => errors.push(event) });
    await app.ready;
    let since = bridge.commands.length;
    value.value = 2;
    await flush();
    expect(texts(bridge, since)).toContain("first: too big");
    expect(log).toEqual(["watcher cleanup"]);
    since = bridge.commands.length;
    mountTwice = true;
    app.update();
    await flush();
    await flush();
    expect(texts(bridge, since)).toContain("second: mount failed");
    expect(errors).toEqual([]);
    app.close();
  });

  test("an effect that starts changing what it reads stops after 100 runs: its error goes to its boundary, else the app's onError, not to the writer", async () => {
    const bridge = new FakeBridge();
    const mode = signal(false);
    let runs: Record<string, number> = {};
    const caught: string[] = [];
    const errors: AppErrorEvent[] = [];
    const Looper = component((props: { name: string }) => {
      const count = signal(0);
      effect(() => {
        runs[props.name] = (runs[props.name] ?? 0) + 1;
        const value = count.value;
        if (mode.value) count.value = value + 1;
      });
      return () => <Text>{props.name}</Text>;
    });
    const app = createApp(() => <Window>
      <ErrorBoundary onError={error => caught.push(message(error))} fallback={<Text>caught</Text>}><Looper name="inside" /></ErrorBoundary>
      <Looper name="outside" />
    </Window>, { bridge, onError: event => errors.push(event) });
    await app.ready;
    runs = {};
    mode.value = true;
    await flush();
    const runaway = "An effect kept changing the signals it reads for 100 runs";
    expect(runs).toEqual({ inside: 100, outside: 100 });
    expect(caught).toEqual([runaway]);
    expect(errors.map(event => [event.source, message(event.error)])).toEqual([["lifecycle", runaway]]);
    mode.value = false;
    expect(runs).toEqual({ inside: 100, outside: 100 });
    app.close();
  });

  test("a boundary inside a memoized subtree shows its fallback and resets though the memo's props did not change", async () => {
    const bridge = new FakeBridge();
    const value = signal(1);
    let reset: (() => void) | undefined;
    const Watcher = component(() => {
      effect(() => { if (value.value > 1) throw new Error("too big"); });
      return () => <Text>watching</Text>;
    });
    const Section = memo(() => <ErrorBoundary fallback={(error, retry) => { reset = retry; return <Text>section: {message(error)}</Text>; }}><Watcher /></ErrorBoundary>);
    const app = createApp(() => <Window><Section /></Window>, { bridge });
    await app.ready;
    let since = bridge.commands.length;
    value.value = 2;
    await flush();
    expect(texts(bridge, since)).toContain("section: too big");
    value.value = 1;
    since = bridge.commands.length;
    reset!();
    await flush();
    expect(texts(bridge, since)).toContain("watching");
    app.close();
  });

  test("errors thrown by event handlers are not caught: they go to the app's onError and the children stay", async () => {
    const bridge = new FakeBridge();
    const errors: AppErrorEvent[] = [];
    const app = createApp(() => <Window>
      <ErrorBoundary fallback={<Text>caught</Text>}>
        <Button id="button" onClick={() => { throw new Error("click failed"); }}>Press</Button>
      </ErrorBoundary>
    </Window>, { bridge, onError: event => errors.push(event) });
    await app.ready;
    const since = bridge.commands.length;
    bridge.emit({ type: "click", id: "button" });
    await flush();
    expect(errors.map(event => [event.source, event.error.message])).toEqual([["event-handler", "click failed"]]);
    expect(texts(bridge, since)).not.toContain("caught");
    app.close();
  });

  test("a fallback of the same component as a child that failed is an instance of its own, and the failed instances are disposed", async () => {
    const tick = signal(0);
    const log: string[] = [];
    const Card = component((initial: { label: string; bad?: boolean; children?: Child }) => {
      if (initial.bad) throw new Error("card failed");
      const { label } = initial;
      log.push(`setup ${label}`);
      effect(() => { log.push(`effect ${label} ${tick.value}`); });
      onMount(() => { log.push(`mount ${label}`); });
      onCleanup(() => log.push(`cleanup ${label}`));
      return props => <Column><Text>card {props.label}</Text>{props.children}</Column>;
    });
    const bridge = new FakeBridge();
    const errors: AppErrorEvent[] = [];
    const app = createApp(() => <Window>
      <ErrorBoundary fallback={<Card label="first fallback" />}><Card bad label="first child" /></ErrorBoundary>
      <ErrorBoundary fallback={<Card label="second fallback" />}><Card label="second child"><Bomb broken={() => true} /></Card></ErrorBoundary>
    </Window>, { bridge, onError: event => errors.push(event) });
    await app.ready;
    expect(errors.map(event => event.error.message)).toEqual([]);
    expect(texts(bridge)).toContain("card first fallback");
    expect(texts(bridge)).toContain("card second fallback");
    expect(log).toEqual([
      "setup first fallback", "effect first fallback 0",
      "setup second child", "effect second child 0", "cleanup second child", "setup second fallback", "effect second fallback 0",
      "mount first fallback", "mount second fallback",
    ]);
    log.length = 0;
    tick.value = 1;
    expect(log).toEqual(["effect first fallback 1", "effect second fallback 1"]);
    app.close();
  });

  test("a failing subtree's later errors stay in its boundary, and the rest of it does not mount", async () => {
    const value = signal(1);
    const log: string[] = [];
    const BadMount = component((props: { name: string }) => {
      onMount(() => { log.push(`mount ${props.name}`); throw new Error(`mount ${props.name}`); });
      return () => <Text>{props.name}</Text>;
    });
    const Watcher = component((props: { name: string }) => {
      effect(() => { if (value.value > 1) throw new Error(`${props.name} too big`); });
      return () => <Text>{props.name}</Text>;
    });
    const caught: string[] = [];
    const errors: AppErrorEvent[] = [];
    const bridge = new FakeBridge();
    const app = createApp(() => <Window>
      <ErrorBoundary onError={error => caught.push(message(error))} fallback={error => <Text>mounts: {message(error)}</Text>}>
        <BadMount name="a" /><BadMount name="b" />
      </ErrorBoundary>
      <ErrorBoundary onError={error => caught.push(message(error))} fallback={error => <Text>effects: {message(error)}</Text>}>
        <Watcher name="c" /><Watcher name="d" />
      </ErrorBoundary>
    </Window>, { bridge, onError: event => errors.push(event) });
    await app.ready;
    value.value = 2;
    await flush();
    expect(log).toEqual(["mount a"]);
    expect(caught).toEqual(["mount a", "c too big"]);
    expect(errors.map(event => `${event.source}: ${event.error.message}`)).toEqual([]);
    expect(texts(bridge)).toContain("mounts: mount a");
    expect(texts(bridge)).toContain("effects: c too big");
    app.close();
  });

  test("catches an error a ref callback throws, before the components around it mount", async () => {
    const bridge = new FakeBridge();
    const caught: string[] = [];
    const errors: AppErrorEvent[] = [];
    const log: string[] = [];
    const app = createApp(() => <Window>
      <ErrorBoundary onError={error => caught.push(message(error))} fallback={error => <Text>ref: {message(error)}</Text>}>
        <Logged name="sibling" log={log} />
        <Text ref={handle => { if (handle) throw new Error("ref failed"); }}>with ref</Text>
      </ErrorBoundary>
    </Window>, { bridge, onError: event => errors.push(event) });
    await app.ready;
    await flush();
    expect(caught).toEqual(["ref failed"]);
    expect(errors.map(event => `${event.source}: ${event.error.message}`)).toEqual([]);
    expect(texts(bridge)).toContain("ref: ref failed");
    expect(log).toEqual(["setup sibling", "cleanup sibling"]);
    app.close();
  });

  test("a lifecycle error no boundary catches goes to the app's onError", async () => {
    const bridge = new FakeBridge();
    const errors: AppErrorEvent[] = [];
    const Bad = component(() => {
      onMount(() => { throw new Error("no boundary"); });
      return () => <Text>bad</Text>;
    });
    const app = createApp(() => <Window><Bad /></Window>, { bridge, onError: event => errors.push(event) });
    await app.ready;
    expect(errors.map(event => [event.source, event.error.message])).toEqual([["lifecycle", "no boundary"]]);
    app.close();
  });
});
