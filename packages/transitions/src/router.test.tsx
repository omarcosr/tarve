import { afterEach, describe, expect, test } from "bun:test";
import { Column, Direction, Text, View, Window, type Child } from "@tarve/core";
import { createHeadlessApp, type HeadlessApp } from "@tarve/headless";
import { createStackRouter, createTabRouter, route, type StackRouter, type TabRouter } from "@tarve/router";
// How `<RouterView>` gives a screen its route: a keep-alive router's hidden screens have theirs.
import { enterScope, leaveScope, type RouteScope } from "../../router/src/context";
import { SharedElement } from "./shared";
import { routeTransitions, TransitionRouterView } from "./router";

const LINEAR = { duration: 200, easing: "linear" } as const;
let app: HeadlessApp | undefined;
// The environment is the process's: a test that reduced motion gives it back.
afterEach(() => { app?.bridge.emit({ type: "environment", fontScale: 1, reducedMotion: false, pointer: "fine" }); app?.close(); app = undefined; });

/** As `<RouterView>` brackets a screen: its route scope opens before it and closes after it. */
function ScopeStart({ scope, depth }: { scope: RouteScope; depth: { value: number } }) {
  depth.value = enterScope(scope);
  return null;
}
function ScopeEnd({ depth }: { depth: { value: number } }) {
  leaveScope(depth.value);
  return null;
}

const routes = {
  one: route("/", () => <Text>One</Text>),
  two: route("/two", () => <Text>Two</Text>),
  three: route("/three", () => <Text>Three</Text>),
};

describe("routeTransitions", () => {
  test("follows the direction of each change", () => {
    const router = createStackRouter({ routes });
    const transitions = routeTransitions(router);
    expect(transitions.direction).toBeUndefined();
    router.push("two");
    expect(transitions.direction).toBe("forward");
    router.pop();
    expect(transitions.direction).toBe("backward");
    router.push("three");
    router.replace("two");
    expect(transitions.direction).toBeUndefined();
    const replaced = transitions.routerTransition({ transition: LINEAR });
    router.push("three");
    router.reset();
    // Not a way back: it cross-fades, as a replace does.
    expect(transitions.direction).toBeUndefined();
    expect(transitions.routerTransition({ transition: LINEAR })).toEqual(replaced);
    expect(routeTransitions(router)).toBe(transitions);
    transitions.dispose();
    router.push("two");
    expect(transitions.direction).toBeUndefined();
  });

  test("a tab further along is forward, an earlier one backward", () => {
    const tabs = createTabRouter({ tabs: { a: { routes: { a: route("/a", () => <Text>A</Text>) } }, b: { routes: { b: route("/b", () => <Text>B</Text>) } } } });
    const transitions = routeTransitions(tabs);
    tabs.select("b");
    expect(transitions.direction).toBe("forward");
    tabs.select("a");
    expect(transitions.direction).toBe("backward");
  });

  test("a router's own direction of a change wins, and its forward action goes forward", () => {
    let emit: (change: object) => void = () => {};
    const router = {
      kind: "stack",
      subscribe(listener: (change: object) => void) { emit = listener; return () => {}; },
    } as unknown as Parameters<typeof routeTransitions>[0];
    const transitions = routeTransitions(router);
    emit({ action: "forward" });
    expect(transitions.direction).toBe("forward");
    emit({ action: "pop", direction: "forward" });
    expect(transitions.direction).toBe("forward");
    emit({ action: "push", direction: "back" });
    expect(transitions.direction).toBe("backward");
    emit({ action: "push", direction: "none" });
    expect(transitions.direction).toBeUndefined();
    transitions.dispose();
  });

  test("slides forward from the end and back from the start, mirrored right to left; a replace cross-fades", () => {
    const router = createStackRouter({ routes });
    const transitions = routeTransitions(router);
    router.push("two");
    const forward = transitions.routerTransition({ transition: LINEAR });
    expect(forward).toEqual({
      push: { enter: { transform: { xPercent: 100 } }, exit: { transform: { xPercent: -100 } } },
      pop: { enter: { transform: { xPercent: 100 } }, exit: { transform: { xPercent: -100 } } },
      transition: { all: LINEAR },
    });
    router.pop();
    const backward = transitions.routerTransition({ transition: LINEAR });
    expect(typeof backward === "object" && backward.pop?.enter).toEqual({ transform: { xPercent: -100 } });
    router.replace("three");
    const replaced = transitions.routerTransition({ transition: LINEAR });
    expect(typeof replaced === "object" && replaced.push).toEqual({ enter: { opacity: 0 }, exit: { opacity: 0 } });
    expect(transitions.routerTransition({ type: "none" })).toBe("none");
    expect(transitions.routerTransition({ transition: { duration: 0 } })).toBe("none");
  });
});

describe("<TransitionRouterView>", () => {
  const RED = "#ff0000", BLUE = "#0000ff";
  const coloured = {
    one: route("/", () => <View style={{ flex: 1, background: RED }} />),
    two: route("/two", () => <View style={{ flex: 1, background: BLUE }} />),
  };
  const screen = (key: string) => `r-screen-${key}`;

  async function mount(rtl = false) {
    const router = createStackRouter({ routes: coloured, id: "r" });
    app = await createHeadlessApp(() => {
      const view = <TransitionRouterView router={router} transition={LINEAR} style={{ width: 400, height: 200 }} />;
      return <Window width={400} height={200}>{rtl ? <Direction dir="rtl">{view}</Direction> : view}</Window>;
    });
    router.attach(app);
    return router;
  }

  function at(x: number): string {
    const frame = app!.pixels();
    const offset = (100 * frame.width + x) * 4;
    return "#" + [0, 1, 2].map(channel => frame.rgba[offset + channel]!.toString(16).padStart(2, "0")).join("");
  }

  test("a push slides the new screen in from the right and a pop back from the left, keeping the old one until it is out", async () => {
    const router = await mount();
    const first = router.route.key;
    router.push("two");
    await app!.settle();
    await app!.advanceMotion(100);
    expect([at(100), at(300)]).toEqual([RED, BLUE]);
    await app!.advanceMotion(150);
    await app!.settle();
    expect((await app!.inspect()).nodes.some(node => node.id === screen(first))).toBe(false);
    expect([at(100), at(300)]).toEqual([BLUE, BLUE]);
    router.pop();
    await app!.settle();
    await app!.advanceMotion(100);
    expect([at(100), at(300)]).toEqual([RED, BLUE]);
  });

  test("right to left, a push comes from the left", async () => {
    const router = await mount(true);
    router.push("two");
    await app!.settle();
    await app!.advanceMotion(100);
    expect([at(100), at(300)]).toEqual([BLUE, RED]);
  });

  test("a switch to a later tab slides it in from the right, the tab going away kept until it is out", async () => {
    const tabs = createTabRouter({
      id: "t",
      tabs: {
        a: { routes: { a: route("/a", () => <View id="tab-a" style={{ flex: 1, background: RED }} />) } },
        b: { routes: { b: route("/b", () => <View style={{ flex: 1, background: BLUE }} />) } },
      },
    });
    app = await createHeadlessApp(() => (
      <Window width={400} height={200}><TransitionRouterView router={tabs} transition={LINEAR} style={{ width: 400, height: 200 }} /></Window>
    ));
    tabs.attach(app);
    await app.settle();
    tabs.select("b");
    await app.settle();
    await app.advanceMotion(100);
    expect([at(100), at(300)]).toEqual([RED, BLUE]);
    await app.advanceMotion(150);
    await app.settle();
    expect([at(100), at(300)]).toEqual([BLUE, BLUE]);
    expect((await app.inspect()).nodes.some(node => node.id === "tab-a")).toBe(false);
    tabs.select("a");
    await app.settle();
    await app.advanceMotion(100);
    expect([at(100), at(300)]).toEqual([RED, BLUE]);
  });

  /**
   * `tabs` telling whether it keeps its hidden tabs mounted (`keepsAlive`); keeping them, its view
   * renders their screens as a keep-alive router does: transparent, each in its own frame id, in
   * its own route scope (the tab router's, with the hidden tab's stack and route).
   */
  function keeping(tabs: TabRouter<any>, keepsAlive: boolean): TabRouter<any> {
    const InScope = ({ scope, children }: { scope: RouteScope; children: Child }) => {
      const depth = { value: 0 };
      return <><ScopeStart scope={scope} depth={depth} />{children}<ScopeEnd depth={depth} /></>;
    };
    const kept = (stack: StackRouter<any>) => new Proxy(stack, {
      get(target, key) {
        if (key !== "definition") return Reflect.get(target, key, target);
        return (name: string) => {
          const definition = target.definition(name);
          const Screen = definition.screen;
          return { ...definition, screen: (props: Parameters<typeof Screen>[0]) => <>
            <Screen {...props} />
            {tabs.tabs.filter(tab => tab !== tabs.active).map(tab => {
              const hidden = tabs.stack(tab);
              const Hidden = hidden.definition(hidden.route.name).screen;
              return (
                <View key={tab} id={`${hidden.id}-screen-${hidden.route.key}`} style={{ position: "absolute", top: 0, left: 0, right: 0, bottom: 0, opacity: 0 }}>
                  <InScope scope={{ navigator: router, stack: hidden, route: hidden.route }}>
                    <Hidden route={hidden.route} params={hidden.route.params} router={hidden} />
                  </InScope>
                </View>
              );
            })}
          </> };
        };
      },
    });
    const router: TabRouter<any> = new Proxy(tabs, {
      get(target, key) {
        if (key === "keepsAlive") return keepsAlive;
        if (key === "current" && keepsAlive) return kept(target.current);
        const value = Reflect.get(target, key, target);
        return typeof value === "function" ? value.bind(target) : value;
      },
    });
    return router;
  }

  test("a tab router keeping its hidden tabs switches at once, the tab going away mounted once, in its own view", async () => {
    for (const keepsAlive of [false, true]) {
      const tabs = createTabRouter({
        id: `k${keepsAlive}`,
        tabs: {
          a: { routes: { a: route("/a", () => <View id="tab-a" style={{ flex: 1, background: RED }} />) } },
          b: { routes: { b: route("/b", () => <View style={{ flex: 1, background: BLUE }} />) } },
        },
      });
      const router = keeping(tabs, keepsAlive);
      const errors: string[] = [];
      // After an error the window empties: a render failing on duplicate ids would render again and again.
      app = await createHeadlessApp(() => (
        <Window width={400} height={200}>{errors.length > 0 ? null : <TransitionRouterView router={router} transition={LINEAR} style={{ width: 400, height: 200 }} />}</Window>
      ), { onError: event => errors.push(event.error.message) });
      tabs.attach(app);
      await app.settle();
      tabs.select("b");
      await app.settle();
      await app.advanceMotion(100);
      expect(errors).toEqual([]);
      // Kept, it is the router's hidden frame; else the tab sliding out.
      if (!keepsAlive) expect([at(100), at(300)]).toEqual([RED, BLUE]);
      const nodes = (await app.inspect()).nodes;
      expect(nodes.filter(node => node.id === "tab-a")).toHaveLength(1);
      expect(nodes.filter(node => node.id === `${tabs.stack("a").id}-screen-${tabs.stack("a").route.key}`)).toHaveLength(1);
      app.close();
      app = undefined;
    }
  });

  test("a tab router keeping its hidden tabs: a shared element of the hidden tab gives its id to the shown tab's, both ways", async () => {
    for (const keepsAlive of [false, true]) {
      const photo = (size: number) => <SharedElement id="avatar" transition={LINEAR} style={{ width: size, height: size, background: RED }} />;
      const tabs = createTabRouter({
        id: `s${keepsAlive}`,
        tabs: {
          feed: { routes: { feed: route("/feed", () => <Column id="feed" padding={10}>{photo(20)}</Column>) } },
          me: { routes: { me: route("/me", () => <Column id="me" padding={40}>{photo(80)}</Column>) } },
        },
      });
      const errors: string[] = [];
      // After an error the window empties: a render failing on duplicate ids would render again and again.
      app = await createHeadlessApp(() => (
        <Window width={400} height={200}>{errors.length > 0 ? null : <TransitionRouterView router={keeping(tabs, keepsAlive)} transition={LINEAR} style={{ width: 400, height: 200 }} />}</Window>
      ), { onError: event => errors.push(event.error.message) });
      tabs.attach(app);
      await app.settle();
      const avatars: unknown[] = [];
      for (const tab of ["me", "feed"] as const) {
        tabs.select(tab);
        await app.settle();
        await app.advanceMotion(250);
        await app.settle();
        const avatar = (await app.inspect()).nodes.filter(node => node.id === "avatar");
        avatars.push(avatar.map(node => node.width));
      }
      expect(errors).toEqual([]);
      expect(avatars).toEqual([[80], [20]]);
      app.close();
      app = undefined;
    }
  });

  test("under reduced motion screens change at once", async () => {
    const router = await mount();
    app!.bridge.emit({ type: "environment", fontScale: 1, reducedMotion: true, pointer: "fine" });
    await app!.settle();
    const first = router.route.key;
    router.push("two");
    await app!.settle();
    expect((await app!.inspect()).nodes.some(node => node.id === screen(first))).toBe(false);
    expect([at(100), at(300)]).toEqual([BLUE, BLUE]);
  });
});
