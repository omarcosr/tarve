import { afterEach, describe, expect, test } from "bun:test";
import { Column, ErrorBoundary, Row, Scroll, Text, View, Window, memo } from "@tarve/core";
import { createHeadlessApp, type HeadlessApp } from "@tarve/headless";
import { createStackRouter, route, type StackRouter } from "@tarve/router";
import { ContentTransition, SharedElement, SharedScope } from "./index";
import { TransitionRouterView } from "./router";

const LINEAR = { duration: 200, easing: "linear" } as const;
const RED = "#ff0000";
const BLUE = "#0000ff";
let app: HeadlessApp | undefined;
// The environment is the process's: a test that reduced motion gives it back.
afterEach(() => { app?.bridge.emit({ type: "environment", fontScale: 1, reducedMotion: false, pointer: "fine" }); app?.close(); app = undefined; });

interface Box { x: number; y: number; width: number; height: number }

/** Where the node shows: its animated box while it moves, else its laid-out box. */
async function shown(id: string): Promise<Box | undefined> {
  const node = (await app!.inspect()).nodes.find(candidate => candidate.id === id);
  if (!node) return undefined;
  const { x, y, width, height } = node.animatedBox ?? node;
  return { x, y, width, height };
}

function pixel(x: number, y: number): [number, number, number] {
  const frame = app!.pixels();
  const at = (Math.round(y) * frame.width + Math.round(x)) * 4;
  return [frame.rgba[at]!, frame.rgba[at + 1]!, frame.rgba[at + 2]!];
}

function sceneNode(id: string) {
  const find = (node: ReturnType<HeadlessApp["bridge"]["scene"]>): typeof node =>
    node?.id === id ? node : node?.children.map(child => find(child)).find(Boolean);
  return find(app!.bridge.scene());
}

function close(actual: Box | undefined, expected: Box) {
  expect(actual).toBeDefined();
  for (const key of ["x", "y", "width", "height"] as const) expect(Math.abs(actual![key] - expected[key])).toBeLessThan(0.5);
}

const middle = (a: Box, b: Box): Box => ({ x: (a.x + b.x) / 2, y: (a.y + b.y) / 2, width: (a.width + b.width) / 2, height: (a.height + b.height) / 2 });

type Rgb = [number, number, number];

/** The pixels' bounding box of a colour. */
function painted(match: (rgb: Rgb) => boolean) {
  const frame = app!.pixels();
  let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
  for (let y = 0; y < frame.height; y++) for (let x = 0; x < frame.width; x++) {
    const at = (y * frame.width + x) * 4;
    if (match([frame.rgba[at]!, frame.rgba[at + 1]!, frame.rgba[at + 2]!])) {
      x0 = Math.min(x0, x); y0 = Math.min(y0, y); x1 = Math.max(x1, x); y1 = Math.max(y1, y);
    }
  }
  return Number.isFinite(x0) ? { x0, y0, x1, y1 } : undefined;
}
const isRed = ([r, g, b]: Rgb) => r > 200 && g < 60 && b < 60;
const isBlue = ([r, g, b]: Rgb) => b > 200 && r < 60 && g < 60;

async function mountPages(routes: Parameters<typeof createStackRouter>[0]["routes"]) {
  const router = createStackRouter({ id: "p", routes });
  app = await createHeadlessApp(() => <Window width={400} height={400}><TransitionRouterView router={router} type="crossfade" transition={LINEAR} /></Window>);
  router.attach(app);
  await app.settle();
  return router;
}

/** A list of 20 rows (the hero in the last, a small red square) and a detail page (the hero a big blue header). */
function listRouter(): StackRouter<any> {
  return createStackRouter({
    id: "s",
    routes: {
      list: route("/", () => (
        <Scroll id="list" style={{ flex: 1 }}>
          <Column gap={8} padding={16}>
            {Array.from({ length: 19 }, (_, index) => <View key={index} style={{ height: 40, background: "#dddddd" }} />)}
            <SharedElement id="hero" transition={LINEAR} style={{ width: 40, height: 40, radius: 20, background: RED }} />
          </Column>
        </Scroll>
      )),
      detail: route("/detail", () => (
        <Column>
          <SharedElement id="hero" transition={LINEAR} style={{ height: 160, radius: 0, background: BLUE }} />
          <Text>Detail</Text>
        </Column>
      )),
    },
  });
}

async function mountRouter(router: StackRouter<any>, type: "crossfade" | "slide" = "crossfade") {
  app = await createHeadlessApp(() => (
    <Window width={400} height={300}>
      <TransitionRouterView router={router} type={type} transition={LINEAR} />
    </Window>
  ));
  router.attach(app);
  app.scrollTo("list", { y: "end" });
  await app.settle();
}

async function navigate(go: () => void) {
  go();
  await app!.settle();
}

describe("<SharedElement> across a list → detail navigation", () => {
  test("flies from where it showed in the scrolled list to the detail header, morphing its colour and corners", async () => {
    const router = listRouter();
    await mountRouter(router);
    const listed = (await shown("hero"))!;
    expect(listed.width).toBe(40);
    await navigate(() => router.push("detail"));
    const header = (await app!.inspect()).nodes.find(node => node.id === "hero")!;
    const landed = { x: header.x, y: header.y, width: header.width, height: header.height };
    expect(landed.width).toBe(400);
    // It leaves the list from where it showed, not from where the list lays it out unscrolled.
    close(await shown("hero"), listed);
    await app!.advanceMotion(100);
    const midway = middle(listed, landed);
    close(await shown("hero"), midway);
    // Half way from red to blue, at full strength while the pages cross-fade: it flies above them.
    const [r, g, b] = pixel(midway.x + midway.width / 2, midway.y + midway.height / 2);
    expect(r).toBeGreaterThan(40);
    expect(b).toBeGreaterThan(40);
    expect(r).toBeLessThan(215);
    expect(b).toBeLessThan(215);
    expect(g).toBeLessThan(20);
    // Its corners are rounder than the header's square ones and less round than the dot's.
    expect(pixel(midway.x + 1, midway.y + 1)).not.toEqual([r, g, b]);
    await app!.advanceMotion(150);
    await app!.settle();
    close(await shown("hero"), landed);
    expect(pixel(landed.x + 1, landed.y + 1)).toEqual([0, 0, 255]);
    // Back in its page's paint once the list is gone.
    expect(sceneNode("hero")?.portal).toBeUndefined();
    expect(sceneNode("list")).toBeUndefined();
  });

  test("going back mid-flight turns it around from where it is, and it lands in its row", async () => {
    const router = listRouter();
    await mountRouter(router);
    const listed = (await shown("hero"))!;
    await navigate(() => router.push("detail"));
    await app!.advanceMotion(100);
    const turning = (await shown("hero"))!;
    await navigate(() => router.pop());
    close(await shown("hero"), turning);
    await app!.advanceMotion(50);
    const back = (await shown("hero"))!;
    // Heading back toward the row, not on toward the header.
    expect(back.width).toBeLessThan(turning.width);
    expect(back.y).toBeGreaterThan(turning.y);
    await app!.advanceMotion(400);
    await app!.settle();
    close(await shown("hero"), listed);
    expect(sceneNode("hero")?.portal).toBeUndefined();
  });

  test("under reduced motion it lands at once", async () => {
    const router = listRouter();
    await mountRouter(router);
    app!.bridge.emit({ type: "environment", fontScale: 1, reducedMotion: true, pointer: "fine" });
    await app!.settle();
    await navigate(() => router.push("detail"));
    const hero = (await app!.inspect()).nodes.find(node => node.id === "hero")!;
    expect(hero.animatedBox).toBeUndefined();
    expect(hero.width).toBe(400);
    expect(sceneNode("hero")?.portal).toBeUndefined();
    expect(sceneNode("list")).toBeUndefined();
  });

  test("leaving a list sliding away, it starts where it showed, not where the list lays it out", async () => {
    const router = await mountPages({
      list: route("/", () => (
        <Column padding={16}>
          <View style={{ transform: { x: 150 } }}>
            <SharedElement id="hero" transition={LINEAR} style={{ width: 40, height: 40, background: RED }} />
          </View>
        </Column>
      )),
      detail: route("/detail", () => <Column><SharedElement id="hero" transition={LINEAR} style={{ width: 200, height: 100, background: RED }} /></Column>),
    });
    const before = painted(isRed);
    expect(before).toEqual({ x0: 166, y0: 16, x1: 205, y1: 55 });
    await navigate(() => router.push("detail"));
    expect(painted(isRed)).toEqual(before);
  });

  test("an element no view shown takes stays with its view as it goes", async () => {
    const GREEN = "#00ff00";
    const router = await mountPages({
      list: route("/", () => (
        <Column padding={16} gap={8}>
          <SharedElement id="hero" transition={LINEAR} style={{ width: 40, height: 40, background: RED }} />
          <SharedElement id="other" transition={LINEAR} style={{ width: 40, height: 40, background: GREEN }} />
          <View id="plain" style={{ width: 40, height: 40, background: GREEN }} />
        </Column>
      )),
      detail: route("/detail", () => <Column><SharedElement id="hero" transition={LINEAR} style={{ height: 100, background: BLUE }} /></Column>),
    });
    const other = (await shown("other"))!;
    const plain = (await shown("plain"))!;
    const both = () => [pixel(other.x + 20, other.y + 20), pixel(plain.x + 20, plain.y + 20)];
    await navigate(() => router.push("detail"));
    const [unpaired, view] = both();
    expect(unpaired).toEqual([0, 255, 0]);
    expect(unpaired).toEqual(view);
    await app!.advanceMotion(100);
    const [fading, fadingView] = both();
    expect(fading).toEqual(fadingView);
    // Half way into the page coming in.
    expect(fading[0]).toBeGreaterThan(40);
  });

  test("an element inside another flies in it, both from where they showed", async () => {
    const card = (big: boolean) => (
      <SharedElement id="card" transition={LINEAR} style={{ width: big ? 300 : 120, height: big ? 200 : 60, background: BLUE, padding: 10 }}>
        <View style={{ direction: "row", padding: 5 }}>
          <SharedElement id="avatar" transition={LINEAR} style={{ width: 20, height: 20, background: RED }} />
        </View>
      </SharedElement>
    );
    const router = await mountPages({
      list: route("/", () => (
        <Scroll id="list" style={{ flex: 1 }}>
          <Column gap={8} padding={16}>
            {Array.from({ length: 12 }, (_, index) => <View key={index} style={{ height: 40, background: "#dddddd" }} />)}
            {card(false)}
            {Array.from({ length: 12 }, (_, index) => <View key={`after-${index}`} style={{ height: 40, background: "#dddddd" }} />)}
          </Column>
        </Scroll>
      )),
      detail: route("/detail", () => <Column padding={30}>{card(true)}</Column>),
    });
    app!.scrollTo("list", { y: 300 });
    await app!.settle();
    const before = { card: painted(isBlue), avatar: painted(isRed) };
    await navigate(() => router.push("detail"));
    expect({ card: painted(isBlue), avatar: painted(isRed) }).toEqual(before);
    await app!.advanceMotion(400);
    await app!.settle();
    // Landed: the avatar in the big card's corner.
    expect(painted(isRed)).toEqual({ x0: 45, y0: 45, x1: 64, y1: 64 });
  });

  test("rows made with memo give their element's id up to a page pushed over them, their copy hidden, and its memo's element lands", async () => {
    const Row = memo(({ index }: { index: number }) => (
      <SharedElement id={`photo-${index}`} transition={LINEAR} style={{ width: 40, height: 40, background: RED }} />
    ));
    const Header = memo(({ index }: { index: number }) => (
      <SharedElement id={`photo-${index}`} transition={LINEAR} style={{ width: 200, height: 120, background: RED }} />
    ));
    const router = createStackRouter({
      id: "m",
      routes: {
        list: route("/", () => <Column gap={8} padding={16}>{[0, 1, 2].map(index => <Row key={index} index={index} />)}</Column>),
        detail: route("/detail", () => <Column padding={30}><Header index={1} /></Column>),
      },
    });
    const errors: string[] = [];
    // After an error the window empties: a render failing on duplicate ids would render again and again.
    app = await createHeadlessApp(() => (
      <Window width={300} height={300}>{errors.length > 0 ? null : <TransitionRouterView router={router} type="crossfade" transition={LINEAR} />}</Window>
    ), { onError: event => errors.push(event.error.message) });
    router.attach(app);
    await app.settle();
    const listed = (await shown("photo-1"))!;
    const list = `m-screen-${router.route.key}`;
    await navigate(() => router.push("detail"));
    expect(errors).toEqual([]);
    expect((await app.inspect()).nodes.filter(node => node.id === "photo-1")).toHaveLength(1);
    close(await shown("photo-1"), listed);
    // The row's copy hides; the rows the detail has no element for stay with their page.
    expect(sceneNode(list)!.children[0]!.children.map(row => row.style.visibility)).toEqual([undefined, "hidden", undefined]);
    expect(sceneNode("photo-1")?.portal).toBe(true);
    await app.advanceMotion(250);
    await app.settle();
    expect(errors).toEqual([]);
    close(await shown("photo-1"), { x: 30, y: 30, width: 200, height: 120 });
    expect(sceneNode(list)).toBeUndefined();
    expect(sceneNode("photo-1")?.portal).toBeUndefined();
  });
});

describe("<SharedElement> in memo rows", () => {
  for (const where of ["router", "scope"] as const) {
    test(`a row appended renders alone, the rows before it stay as they are (${where})`, async () => {
      const state = { count: 30 };
      const renders: number[] = [];
      const Line = memo(({ index }: { index: number }) => {
        renders.push(index);
        return <SharedElement id={`row-${index}`} style={{ width: 20, height: 4, background: RED }} />;
      });
      const list = () => <Column>{Array.from({ length: state.count }, (_, index) => <Line key={index} index={index} />)}</Column>;
      const router = createStackRouter({ id: `rows-${where}`, routes: { list: route("/", list) } });
      app = await createHeadlessApp(() => (
        <Window width={300} height={400}>
          {where === "router" ? <TransitionRouterView router={router} type="crossfade" transition={LINEAR} /> : <SharedScope active>{list()}</SharedScope>}
        </Window>
      ));
      if (where === "router") router.attach(app);
      await app.settle();
      for (let added = 0; added < 3; added++) {
        renders.length = 0;
        state.count++;
        app.update();
        await app.settle();
        expect(renders).toEqual([state.count - 1]);
      }
      renders.length = 0;
      app.update();
      await app.settle();
      expect(renders).toEqual([]);
    });
  }
});

describe("<SharedElement> in two apps", () => {
  test("each app's element of an id keeps it: neither flies nor hides", async () => {
    const other = await createHeadlessApp(() => (
      <Window width={200} height={200}><SharedElement id="avatar" style={{ width: 60, height: 20, background: BLUE }} /></Window>
    ));
    try {
      app = await createHeadlessApp(() => (
        <Window width={200} height={200}><SharedElement id="avatar" style={{ width: 20, height: 20, background: RED }} /></Window>
      ));
      for (const each of [other, app, other, app]) await each.settle();
      const avatar = (scene: ReturnType<HeadlessApp["bridge"]["scene"]>): typeof scene =>
        scene?.id === "avatar" ? scene : scene?.children.map(avatar).find(Boolean);
      for (const each of [app, other]) {
        const node = avatar(each.bridge.scene());
        expect(node).toBeDefined();
        expect(node!.portal).toBeUndefined();
        expect(node!.style.visibility).toBeUndefined();
      }
    } finally {
      other.close();
    }
  });
});

describe("<SharedScope>", () => {
  test("pages made with memo, each in its own scope: the page going away hides its copy as the new page's element takes the id", async () => {
    const state = { pages: ["a"], current: "a" };
    const Page = memo(({ name, active, size }: { name: string; active: boolean; size: number }) => (
      <SharedScope active={active}>
        <Column id={`page-${name}`} padding={10}>
          <SharedElement id="avatar" transition={LINEAR} style={{ width: size, height: size, background: RED }} />
        </Column>
      </SharedScope>
    ));
    app = await createHeadlessApp(() => (
      <Window width={400} height={300}>
        <Row>{state.pages.map(name => <Page key={name} name={name} active={name === state.current} size={name === "a" ? 20 : 80} />)}</Row>
      </Window>
    ));
    await app.settle();
    state.pages = ["a", "b"];
    state.current = "b";
    app.update();
    await app.settle();
    const copy = sceneNode("page-a")!.children[0]!;
    expect(copy.id).not.toBe("avatar");
    expect(copy.style.visibility).toBe("hidden");
    expect((await app.inspect()).nodes.filter(node => node.id === "avatar").map(node => node.width)).toEqual([80]);
    // Back: the first page's element takes the id again, the second's copy hides.
    state.current = "a";
    app.update();
    await app.settle();
    expect(sceneNode("page-b")!.children[0]!.style.visibility).toBe("hidden");
    expect((await app.inspect()).nodes.filter(node => node.id === "avatar").map(node => node.width)).toEqual([20]);
  });

  test("a throw inside a scope going away, caught around it, leaves the elements after it shown", async () => {
    const state = { fail: true };
    function MaybeThrow() {
      if (state.fail) throw new Error("boom");
      return <View id="fine" />;
    }
    app = await createHeadlessApp(() => (
      <Window width={200} height={200}>
        <ErrorBoundary fallback={<View id="fallback" />}>
          <SharedScope active={false}><MaybeThrow /></SharedScope>
        </ErrorBoundary>
        <SharedElement id="solo" style={{ width: 20, height: 20, background: RED }} />
      </Window>
    ));
    await app.settle();
    const ids = async () => (await app!.inspect()).nodes.map(node => node.id);
    expect(await ids()).toContain("fallback");
    expect(await ids()).toContain("solo");
    state.fail = false;
    app.update();
    await app.settle();
    expect(await ids()).toContain("solo");
    expect(pixel(10, 10)).toEqual([255, 0, 0]);
  });

  test("an element whose render a throw no boundary catches abandoned flies in the next render", async () => {
    const state = { away: false, fail: false };
    function MaybeThrow() {
      if (state.fail) throw new Error("boom");
      return null;
    }
    const Shown = memo(() => <Column><SharedElement id="logo" style={{ width: 20, height: 20 }} /><MaybeThrow /></Column>);
    const errors: unknown[] = [];
    app = await createHeadlessApp(() => (
      <Window width={200} height={200}>
        <Shown />
        {state.away ? <SharedScope active={false}><SharedElement id="logo" style={{ width: 80, height: 20 }} /></SharedScope> : null}
      </Window>
    ), { onError: event => { errors.push(event.error); } });
    await app.settle();
    // The copy going away makes the one shown fly: the render that would show it throws.
    state.away = state.fail = true;
    app.update();
    await app.settle();
    expect(errors).toHaveLength(1);
    expect(sceneNode("logo")?.portal).toBeUndefined();
    state.fail = false;
    app.update();
    await app.settle();
    expect(sceneNode("logo")?.portal).toBe(true);
  });

  test("a render that keeps failing as a new element takes the id of one after it: reported, without rendering again", async () => {
    const state = { added: false };
    let views = 0;
    const errors: unknown[] = [];
    app = await createHeadlessApp(() => {
      // Ends a render loop.
      if (++views > 50) state.added = false;
      return (
        <Window width={200} height={200}>
          {state.added ? <SharedElement id="dup" style={{ width: 40, height: 20 }} /> : null}
          <SharedElement id="dup" style={{ width: 20, height: 20 }} />
        </Window>
      );
    }, { onError: event => { errors.push(event.error); } });
    await app.settle();
    state.added = true;
    app.update();
    await app.settle();
    const failed = views;
    for (let i = 0; i < 5; i++) await new Promise(resolve => setTimeout(resolve, 10));
    expect(views).toBe(failed);
    expect(errors).toHaveLength(1);
  });
});

describe("<SharedElement> in a <ContentTransition>", () => {
  test("the element of the page shown takes the id; the page going away keeps a hidden copy", async () => {
    const state = { page: "a" };
    const avatar = (size: number) => <SharedElement id="avatar" transition={LINEAR} style={{ width: size, height: size, background: RED }} />;
    app = await createHeadlessApp(() => (
      <Window width={400} height={300}>
        <ContentTransition value={state.page} transition={LINEAR} style={{ flex: 1 }}>
          {state.page === "a"
            ? <Column id="page-a" padding={10}>{avatar(20)}</Column>
            : <Column id="page-b" padding={100}>{avatar(80)}</Column>}
        </ContentTransition>
      </Window>
    ));
    const before = (await shown("avatar"))!;
    state.page = "b";
    app.update();
    await app.settle();
    close(await shown("avatar"), before);
    const copy = sceneNode("page-a")!.children[0]!;
    expect(copy.id).not.toBe("avatar");
    expect(copy.style.visibility).toBe("hidden");
    expect(sceneNode("avatar")?.portal).toBe(true);
    await app.advanceMotion(250);
    await app.settle();
    close(await shown("avatar"), { x: 100, y: 100, width: 80, height: 80 });
    expect(sceneNode("page-a")).toBeUndefined();
    expect(sceneNode("avatar")?.portal).toBeUndefined();
  });

  test("a page changed away from before any frame goes with its element: the one shown lands in its view", async () => {
    const state = { page: "a" };
    const size: Record<string, number> = { a: 20, b: 40, c: 80 };
    app = await createHeadlessApp(() => (
      <Window width={400} height={300}>
        <ContentTransition value={state.page} transition={LINEAR} style={{ flex: 1 }}>
          <Column id={`page-${state.page}`} padding={10}>
            <SharedElement id="avatar" transition={LINEAR} style={{ width: size[state.page], height: size[state.page], background: RED }} />
          </Column>
        </ContentTransition>
      </Window>
    ));
    for (const page of ["b", "c"]) {
      state.page = page;
      app.update();
      await app.settle();
    }
    await app.advanceMotion(250);
    await app.settle();
    expect(sceneNode("page-a")).toBeUndefined();
    expect(sceneNode("page-b")).toBeUndefined();
    expect(sceneNode("avatar")?.portal).toBeUndefined();
    close(await shown("avatar"), { x: 10, y: 10, width: 80, height: 80 });
  });

  test("in a memo, the element of the page going away gives its id up too, its copy hidden, and the one shown lands", async () => {
    const state = { page: "a" };
    const Card = memo(({ size }: { size: number }) => <SharedElement id="avatar" transition={LINEAR} style={{ width: size, height: size, background: RED }} />);
    const errors: string[] = [];
    // After an error the window empties: a render failing on duplicate ids would render again and again.
    app = await createHeadlessApp(() => (
      <Window width={400} height={300}>
        {errors.length > 0 ? null : <ContentTransition value={state.page} transition={LINEAR} style={{ flex: 1 }}>
          {state.page === "a"
            ? <Column id="page-a" padding={10}><Card size={20} /></Column>
            : <Column id="page-b" padding={100}><Card size={80} /></Column>}
        </ContentTransition>}
      </Window>
    ), { onError: event => errors.push(event.error.message) });
    const before = (await shown("avatar"))!;
    state.page = "b";
    app.update();
    await app.settle();
    expect(errors).toEqual([]);
    expect((await app.inspect()).nodes.filter(node => node.id === "avatar")).toHaveLength(1);
    const copy = sceneNode("page-a")!.children[0]!;
    expect(copy.id).not.toBe("avatar");
    expect(copy.style.visibility).toBe("hidden");
    expect(sceneNode("avatar")?.portal).toBe(true);
    close(await shown("avatar"), before);
    await app.advanceMotion(250);
    await app.settle();
    expect(errors).toEqual([]);
    close(await shown("avatar"), { x: 100, y: 100, width: 80, height: 80 });
    expect(sceneNode("page-a")).toBeUndefined();
    expect(sceneNode("avatar")?.portal).toBeUndefined();
  });
});
