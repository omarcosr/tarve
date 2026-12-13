import { describe, expect, test } from "bun:test";
import type { NativeCommand, NativeEvent, NativeNode, SceneDocument } from "./protocol";
import { createApp } from "./app";
import type { NativeBridge } from "./bridge";
import { Text, View, Window } from "./components";
import { Slider } from "./controls";
import { memo } from "./memo";
import { batch, signal } from "./signal";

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

const flush = () => new Promise(resolve => setTimeout(resolve, 0));
/** The texts the commands set on node `id`, in the order native applies them. */
const sentTexts = (commands: NativeCommand[], id: string): string[] => {
  const texts: string[] = [];
  const visit = (value: unknown): void => {
    if (Array.isArray(value)) { for (const item of value) visit(item); return; }
    if (!value || typeof value !== "object") return;
    const record = value as Record<string, unknown>;
    if (record.id === id && typeof record.text === "string") texts.push(record.text);
    for (const item of Object.values(record)) visit(item);
  };
  for (const command of commands) visit(JSON.parse(JSON.stringify(command)));
  return texts;
};
const find = (node: NativeNode, kind: string): NativeNode | undefined =>
  node.kind === kind ? node : node.children.map(child => find(child, kind)).find(Boolean);

describe("signals", () => {
  test("a bound text and style start at the signal's value and update without a render", async () => {
    const bridge = new FakeBridge();
    const count = signal(1);
    const color = signal("#ff0000");
    let renders = 0;
    const app = createApp(() => {
      renders++;
      return <Window title="s"><View id="box" style={{ background: color }}><Text id="label">Clicks: {count}</Text></View></Window>;
    }, { bridge });
    await app.ready;
    expect(find(bridge.document!.root, "text")?.text).toBe("Clicks: 1");
    expect(bridge.document!.root.children[0]!.style.background).toBe("#ff0000");
    bridge.commands.length = 0;
    batch(() => { count.value = 2; color.value = "#00ff00"; });
    await flush();
    expect(renders).toBe(1);
    expect(bridge.commands).toEqual([{ type: "setNodes", nodes: [
      { id: "label", text: "Clicks: 2" },
      { id: "box", style: { background: "#00ff00" } },
    ] }]);
    // A later render reads the signals and finds nothing new to send for them.
    bridge.commands.length = 0;
    app.update();
    await flush();
    expect(bridge.commands.filter(command => command.type === "patch" || command.type === "mutate")).toEqual([]);
    app.close();
  });

  test("a media time signal moves a bound slider and clock without a render", async () => {
    let emit: (event: NativeEvent) => void = () => {};
    const bridge = new FakeBridge();
    const start = bridge.start.bind(bridge);
    bridge.start = (document, onEvent) => { emit = onEvent; start(document, onEvent); };
    const time = signal(0);
    let renders = 0;
    const app = createApp(() => {
      renders++;
      return <Window title="s">
        <audio id="song" src="song.m4a" time={time} />
        <Text id="clock">{time}</Text>
        <Slider id="seek" value={time} min={0} max={10} />
      </Window>;
    }, { bridge });
    await app.ready;
    bridge.commands.length = 0;
    emit({ type: "media", id: "song", event: "timeupdate", time: 3 } as NativeEvent);
    await flush();
    expect(time.value).toBe(3);
    expect(renders).toBe(1);
    const patch = bridge.commands.find(command => command.type === "patch") as { nodes: NativeNode[] } | undefined;
    expect(patch?.nodes.map(node => [node.id, node.control?.value])).toEqual([["seek", 3]]);
    expect(bridge.commands.some(command => command.type === "setNodes")).toBe(true);
    // Past `max` the thumb stays at the end; a later render finds nothing to send.
    time.value = 12;
    await flush();
    bridge.commands.length = 0;
    app.update();
    await flush();
    expect(bridge.commands.filter(command => command.type === "patch" || command.type === "mutate")).toEqual([]);
    app.close();
  });

  test("several changed signals send each bound text once per flush", async () => {
    const bridge = new FakeBridge();
    const a = signal(1);
    const b = signal(2);
    const foreground = signal("#112233");
    const parts = [a, " / ", b, " / ", a];
    const app = createApp(() => (
      <Window><Text id="first" style={{ foreground }}>{parts}</Text><Text id="second">{parts}</Text></Window>
    ), { bridge });
    try {
      await app.ready;
      bridge.commands.length = 0;
      batch(() => { a.value = 3; b.value = 4; foreground.value = "#445566"; });
      await flush();
      expect(bridge.commands).toEqual([{ type: "setNodes", nodes: [
        { id: "first", text: "3 / 4 / 3" }, { id: "second", text: "3 / 4 / 3" },
        { id: "first", style: { foreground: "#445566" } },
      ] }]);
      bridge.commands.length = 0;
      a.value = 6;
      b.value = 5;
      await flush();
      expect(bridge.commands).toEqual([{ type: "setNodes", nodes: [
        { id: "first", text: "6 / 5 / 6" }, { id: "second", text: "6 / 5 / 6" },
      ] }]);
    } finally {
      app.close();
    }
  });

  test("a slider signal patches the current native edit once", async () => {
    let emit: (event: NativeEvent) => void = () => {};
    const bridge = new FakeBridge();
    const start = bridge.start.bind(bridge);
    bridge.start = (document, onEvent) => { emit = onEvent; start(document, onEvent); };
    const position = signal(0);
    const app = createApp(() => (
      <Window><Slider id="seek" value={position} onValueChange={value => { position.value = value + 1; }} /></Window>
    ), { bridge });
    try {
      await app.ready;
      position.value = 1;
      await flush();
      bridge.commands.length = 0;
      emit({ type: "valueChange", id: "seek", value: 2 });
      await flush();
      expect(position.value).toBe(3);
      const patches = bridge.commands.filter(command => command.type === "patch");
      expect(patches.map(command => command.nodes.map(node => [node.id, node.control?.value]))).toEqual([[["seek", 3]]]);
      expect(bridge.commands.some(command => command.type === "mutate" || command.type === "update")).toBe(false);
    } finally {
      app.close();
    }
  });

  test("a bare signal child is its own text", async () => {
    const bridge = new FakeBridge();
    const name = signal("a");
    const app = createApp(() => <Window title="s"><View>{name}</View></Window>, { bridge });
    await app.ready;
    expect(find(bridge.document!.root, "text")?.text).toBe("a");
    bridge.commands.length = 0;
    name.value = "b";
    await flush();
    expect(bridge.commands).toHaveLength(1);
    expect((bridge.commands[0] as { nodes: { text?: string }[] }).nodes[0]!.text).toBe("b");
    app.close();
  });

  test("a render that drops a label's signals before their flush keeps the rendered text", async () => {
    const bridge = new FakeBridge();
    const a = signal(1);
    const b = signal(2);
    let finished = false;
    const app = createApp(() => (
      <Window><Text id="label">{finished ? "done" : [a, "-", b]}</Text></Window>
    ), { bridge });
    try {
      await app.ready;
      bridge.commands.length = 0;
      finished = true;
      app.update();
      a.value = 7;
      b.value = 8;
      await flush();
      expect(sentTexts(bridge.commands, "label").at(-1)).toBe("done");
    } finally {
      app.close();
    }
  });

  test("a render that keeps some of a signal's bindings, drops one and adds one sets the bound nodes in order", async () => {
    const bridge = new FakeBridge();
    const value = signal("a");
    let rows = [1, 2, 3];
    let extra = false;
    const Row = memo((props: { id: number }) => <Text id={`row-${props.id}`}>{value}</Text>);
    const app = createApp(() => (
      <Window title="s">{rows.map(id => <Row key={id} id={id} />)}{extra ? <Text id="extra">{value}</Text> : null}</Window>
    ), { bridge });
    try {
      await app.ready;
      rows = [1, 3];
      extra = true;
      app.update();
      await flush();
      bridge.commands.length = 0;
      value.value = "b";
      await flush();
      expect(bridge.commands).toEqual([{ type: "setNodes", nodes: [
        { id: "row-1", text: "b" }, { id: "row-3", text: "b" }, { id: "extra", text: "b" },
      ] }]);
      rows = [1, 3, 4];
      app.update();
      await flush();
      bridge.commands.length = 0;
      value.value = "c";
      await flush();
      expect(bridge.commands).toEqual([{ type: "setNodes", nodes: [
        { id: "row-1", text: "c" }, { id: "row-3", text: "c" }, { id: "row-4", text: "c" }, { id: "extra", text: "c" },
      ] }]);
      bridge.commands.length = 0;
      app.update();
      await flush();
      expect(bridge.commands.filter(command => command.type === "patch" || command.type === "mutate")).toEqual([]);
    } finally {
      app.close();
    }
  });

  test("a binding kept across renders keeps no earlier tree alive", async () => {
    const value = signal("a");
    let collected = false;
    const registry = new FinalizationRegistry(() => { collected = true; });
    // Holds nothing it is sent: only the registry sees the first tree.
    const bridge: NativeBridge = {
      start(document, onEvent) { registry.register(document.root, 0); onEvent({ type: "ready" }); },
      send() {},
      join() {},
    };
    let version = 0;
    const Row = memo(() => <Text id="bound">{value}</Text>);
    const app = createApp(() => (
      <Window title="s"><Row />{Array.from({ length: 200 }, (_, i) => <Text key={`${version}-${i}`}>{i}</Text>)}</Window>
    ), { bridge });
    try {
      await app.ready;
      value.value = "b";
      await flush();
      while (version < 2) {
        version++;
        app.update();
        await flush();
      }
      for (let attempt = 0; attempt < 50 && !collected; attempt++) {
        Bun.gc(true);
        await new Promise(resolve => setImmediate(resolve));
      }
      expect(collected).toBe(true);
    } finally {
      app.close();
    }
  });

  test("inspect right after a signal set sees the new text", async () => {
    // Native answers `inspect` with the label text it was sent before the request.
    let emit: (event: NativeEvent) => void = () => {};
    const bridge = new FakeBridge();
    const start = bridge.start.bind(bridge);
    bridge.start = (document, onEvent) => { emit = onEvent; start(document, onEvent); };
    bridge.send = command => {
      bridge.commands.push(command);
      if (command.type !== "inspect") return;
      const label = sentTexts(bridge.commands, "label").at(-1) ?? find(bridge.document!.root, "text")?.text;
      queueMicrotask(() => emit({ type: "inspect", requestId: command.requestId, snapshot: { label } } as unknown as NativeEvent));
    };
    const count = signal(1);
    const app = createApp(() => <Window><Text id="label">{count}</Text></Window>, { bridge });
    try {
      await app.ready;
      count.value = 2;
      expect(await app.inspect()).toEqual({ label: "2" } as never);
    } finally {
      app.close();
    }
  });
});
