import { describe, expect, test } from "bun:test";
import { Surface, Window, createApp, type NativeBridge, type SurfaceEvent } from "./index";
import { jsx } from "./jsx-runtime";
import { compileTree } from "./reconciler";
import { surfaceController, trackSurfaceHandles } from "./surface";
import type { NativeCommand, NativeEvent } from "./protocol";

describe("<surface>", () => {
  test("compiles to a native surface node whose onSurface is a handler", () => {
    const onSurface = () => {};
    const tree = compileTree(
      <Window title="t">
        <surface id="player" style={{ width: 320, height: 180 }} onSurface={onSurface} />
        <Surface id="game" native style={{ flex: 1 }} />
      </Window>,
    );
    expect(tree.nodes.get("player")?.kind).toBe("surface");
    expect(tree.nodes.get("game")?.kind).toBe("surface");
    expect(tree.handlers.get("player")?.onSurface).toBe(onSurface);
    expect(tree.nodes.get("player")?.native).toBeUndefined();
    expect(tree.nodes.get("game")?.native).toBe(true);
    // Surface opt-ins only: a view given them, or a surface given them as anything but true, takes neither.
    const ignored = compileTree(<Window title="t">
      {jsx("view", { id: "plain", native: true, frames: true })}
      {jsx("surface", { id: "unset", native: 1, frames: "true" })}
    </Window>).nodes;
    expect(["plain", "unset"].map(id => [ignored.get(id)?.native, ignored.get(id)?.frames])).toEqual([[undefined, undefined], [undefined, undefined]]);
  });

  test("the controller attaches a swap chain pointer and detaches it", () => {
    const sent: NativeCommand[] = [];
    const surface = surfaceController("player", command => sent.push(command));
    surface.attach(0x1234n);
    surface.attach("0xbeef");
    surface.attach(42);
    surface.detach();
    expect(sent).toEqual([
      { type: "surface", id: "player", action: "attach", swapChain: "4660" },
      { type: "surface", id: "player", action: "attach", swapChain: "0xbeef" },
      { type: "surface", id: "player", action: "attach", swapChain: "42" },
      { type: "surface", id: "player", action: "detach" },
    ]);
    expect(() => surface.attach(2 ** 60)).toThrow();
  });

  test("present needs a frames handle, which surface events keep", () => {
    const handles = new Map<string, bigint>();
    const surface = surfaceController("player", () => {}, id => handles.get(id));
    expect(surface.present(new Uint8Array(16), 2, 2)).toBe(false);
    const base = { type: "surface", id: "player", width: 2, height: 2, scale: 1 } as const;
    trackSurfaceHandles(handles, { ...base, event: "ready", handle: "7", handleType: "TarveFrames" });
    expect(handles.get("player")).toBe(7n);
    expect(() => surface.present(new Uint8Array(8), 2, 2)).toThrow(RangeError);
    trackSurfaceHandles(handles, { ...base, event: "ready", handle: "9", handleType: "ISwapChainPanelNative" });
    expect(handles.has("player")).toBe(false);
    trackSurfaceHandles(handles, { ...base, event: "ready", handle: "8", handleType: "TarveFrames" });
    trackSurfaceHandles(handles, { ...base, event: "destroyed" });
    expect(handles.has("player")).toBe(false);
  });

  test("frames compiles onto the node, and the frame a producer asked for reaches onSurface without a render", async () => {
    let emit: (event: NativeEvent) => void = () => {};
    const bridge: NativeBridge = {
      start(_document, onEvent) { emit = onEvent; onEvent({ type: "ready" }); },
      send(_command: NativeCommand) {},
      join() {},
    };
    const seen: SurfaceEvent["type"][] = [];
    let renders = 0;
    const app = createApp(() => {
      renders++;
      return <Window><surface id="anim" frames style={{ width: 20, height: 20 }} onSurface={event => { seen.push(event.type); }} /></Window>;
    }, { bridge });
    await app.ready;
    expect(compileTree(<Window><surface id="anim" frames /></Window>).nodes.get("anim")?.frames).toBe(true);
    const settled = () => new Promise<void>(resolve => queueMicrotask(resolve));
    const base = { type: "surface", id: "anim", width: 20, height: 20, scale: 1 } as const;
    const before = renders;
    emit({ ...base, event: "frame" });
    await settled();
    expect([seen, renders - before]).toEqual([["frame"], 0]);
    // Other surface events render, as element events do.
    emit({ ...base, event: "resize" });
    await settled();
    expect([seen, renders - before]).toEqual([["frame", "resize"], 1]);
    app.close();
  });
});
