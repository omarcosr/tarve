import { afterEach, describe, expect, test } from "bun:test";
import { Direction, View, Window } from "@tarve/core";
import { createHeadlessApp, type HeadlessApp } from "@tarve/headless";
import { ContentTransition, type ContentTransitionProps } from "./index";

const LINEAR = { duration: 200, easing: "linear" } as const;
const COLOURS: Record<string, string> = { a: "#ff0000", b: "#0000ff", c: "#00ff00" };
let app: HeadlessApp | undefined;
// The environment is the process's: a test that reduced motion gives it back.
afterEach(() => { app?.bridge.emit({ type: "environment", fontScale: 1, reducedMotion: false, pointer: "fine" }); app?.close(); app = undefined; });

/** A 400×200 view of the page for `state.value`, filled with its colour (a red, b blue, c green). */
async function mount(state: Partial<ContentTransitionProps> & { value: string; rtl?: boolean }, options: { renderAfterHandlers?: boolean } = {}) {
  app = await createHeadlessApp(() => {
    const content = (
      <ContentTransition id="content" value={state.value} type={state.type} direction={state.direction} transition={state.transition ?? LINEAR} style={{ width: 400, height: 200 }}>
        <View id={`page-${state.value}`} style={{ flex: 1, background: COLOURS[state.value] }} />
      </ContentTransition>
    );
    return <Window width={400} height={200}>{state.rtl ? <Direction dir="rtl">{content}</Direction> : content}</Window>;
  }, options);
  return app;
}

async function shown(id: string) {
  return (await app!.inspect()).nodes.find(node => node.id === id);
}

/** The colour shown at (x, 100). */
function at(x: number): string {
  const frame = app!.pixels();
  const offset = (100 * frame.width + x) * 4;
  const [r, g, b] = [frame.rgba[offset]!, frame.rgba[offset + 1]!, frame.rgba[offset + 2]!];
  return "#" + [r, g, b].map(channel => channel.toString(16).padStart(2, "0")).join("");
}

async function change(state: { value: string }, value: string, extra: Partial<ContentTransitionProps> = {}) {
  Object.assign(state, { value, ...extra });
  app!.update();
  await app!.settle();
}

describe("<ContentTransition>", () => {
  test("a cross-fade keeps the leaving child until its fade ends", async () => {
    const state = { value: "a" };
    await mount(state);
    await change(state, "b");
    expect(at(200)).toBe(COLOURS.a);
    await app!.advanceMotion(100);
    await app!.settle();
    expect(await shown("page-a")).toBeDefined();
    const [r, b] = [parseInt(at(200).slice(1, 3), 16), parseInt(at(200).slice(5, 7), 16)];
    expect(r).toBeGreaterThan(40);
    expect(b).toBeGreaterThan(40);
    await app!.advanceMotion(150);
    await app!.settle();
    expect(await shown("page-a")).toBeUndefined();
    expect(at(200)).toBe(COLOURS.b);
  });

  test("a slide pushes the new child in from the end going forward and from the start going back", async () => {
    const state: { value: string; type: "slide"; direction?: "forward" | "backward" } = { value: "a", type: "slide" };
    await mount(state);
    await change(state, "b", { direction: "forward" });
    // Half way: a is the left half, b the right half.
    await app!.advanceMotion(100);
    expect([at(100), at(300)]).toEqual([COLOURS.a, COLOURS.b]);
    await app!.advanceMotion(150);
    await app!.settle();
    expect([at(100), at(300)]).toEqual([COLOURS.b, COLOURS.b]);
    await change(state, "c", { direction: "backward" });
    await app!.advanceMotion(100);
    expect([at(100), at(300)]).toEqual([COLOURS.c, COLOURS.b]);
  });

  test("right to left, a forward slide comes from the left", async () => {
    const state: { value: string; type: "slide"; rtl: boolean } = { value: "a", type: "slide", rtl: true };
    await mount(state);
    await change(state, "b");
    await app!.advanceMotion(100);
    expect([at(100), at(300)]).toEqual([COLOURS.b, COLOURS.a]);
  });

  test("changing back mid-flight turns the leaving child around and drops none", async () => {
    const state: { value: string; type: "slide"; direction?: "forward" | "backward" } = { value: "a", type: "slide" };
    await mount(state);
    await change(state, "b");
    await app!.advanceMotion(100);
    await change(state, "a", { direction: "backward" });
    // No jump: both are where they were.
    expect([at(100), at(300)]).toEqual([COLOURS.a, COLOURS.b]);
    await app!.advanceMotion(400);
    await app!.settle();
    expect([at(100), at(300)]).toEqual([COLOURS.a, COLOURS.a]);
    expect(await shown("page-b")).toBeUndefined();
    expect(parentOf("page-a")).toBeDefined();
  });

  for (const type of ["crossfade", "scale"] as const) {
    test(`${type}: a child changed away from before any frame moved it goes too`, async () => {
      const state: { value: string; type: typeof type } = { value: "a", type };
      await mount(state);
      await change(state, "b");
      await change(state, "c");
      await app!.advanceMotion(250);
      await app!.settle();
      expect(await shown("page-a")).toBeUndefined();
      expect(await shown("page-b")).toBeUndefined();
      expect(at(200)).toBe(COLOURS.c);
    });
  }

  test("the end of an animation before its exit, heard late, does not take the leaving child away", async () => {
    const state: { value: string; type: "slide" } = { value: "a", type: "slide" };
    await mount(state);
    await change(state, "b");
    app!.bridge.emit({ type: "motionComplete", id: parentOf("page-a")!.id, property: "transform" });
    await app!.settle();
    expect(await shown("page-a")).toBeDefined();
    await app!.advanceMotion(250);
    await app!.settle();
    expect(await shown("page-a")).toBeUndefined();
  });

  test("renderAfterHandlers: false: the leaving child goes when its fade ends", async () => {
    const state = { value: "a" };
    await mount(state, { renderAfterHandlers: false });
    await change(state, "b");
    await app!.advanceMotion(250);
    await app!.settle();
    expect(await shown("page-a")).toBeUndefined();
    expect(at(200)).toBe(COLOURS.b);
  });

  test("the leaving child takes no input", async () => {
    const state = { value: "a" };
    await mount(state);
    await change(state, "b");
    expect(parentOf("page-a")?.inert).toBe(true);
    expect(parentOf("page-b")?.inert).toBeUndefined();
  });

  test("type none swaps at once", async () => {
    const state: { value: string; type: "none" } = { value: "a", type: "none" };
    await mount(state);
    await change(state, "b");
    expect(await shown("page-a")).toBeUndefined();
    expect(at(200)).toBe(COLOURS.b);
  });

  test("under reduced motion children change at once", async () => {
    const state: { value: string; type: "slide" } = { value: "a", type: "slide" };
    await mount(state);
    app!.bridge.emit({ type: "environment", fontScale: 1, reducedMotion: true, pointer: "fine" });
    await app!.settle();
    await change(state, "b");
    expect(await shown("page-a")).toBeUndefined();
    expect([at(100), at(300)]).toEqual([COLOURS.b, COLOURS.b]);
  });
});

/** The scene node (as the app sent it) holding `id`: the child box the transition made for it. */
function parentOf(id: string) {
  type Node = NonNullable<ReturnType<HeadlessApp["bridge"]["scene"]>>;
  const find = (node: Node): Node | undefined =>
    node.children.some(child => child.id === id) ? node : node.children.map(find).find(Boolean);
  return find(app!.bridge.scene()!);
}
