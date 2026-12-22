/**
 * The @tarve/router scenarios every runtime runs: Bun (`bun test`), Node.js (`node --test`) and
 * txiki.js (an executable), from scenarios.test.ts and txiki.ts (scripts/smoke-router-runtimes.ts drives the
 * last two). Only the package API and plain thrown errors: txiki.js has no `expect`. Async guards
 * wait on promises the scenario resolves; screens render on the headless runtime's manual clock.
 */
import { Button, Column, Modal, Scroll, Text, Window, component, type Child } from "@tarve/core";
import { createHeadlessApp, type HeadlessApp } from "@tarve/headless";
import {
  Link, Outlet, RouterView, TabRouterView, createStackRouter, createTabRouter, onActivated, onDeactivated, route, useParams, useRoute,
  type KeepAliveOptions, type Navigation, type NavigationGuard, type RouteChange, type ScreenProps,
} from "../src/index";

export interface Scenario {
  name: string;
  run(): Promise<void>;
}

function equal(actual: unknown, expected: unknown, what: string): void {
  const a = JSON.stringify(actual), e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}: expected ${e}, got ${a}`);
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

const screen = (name: string) => () => <Text id={name}>{name}</Text>;
const paths = (stack: readonly { path: string }[]) => stack.map(entry => entry.path);

async function open(view: () => Child): Promise<HeadlessApp> {
  return createHeadlessApp(() => <Window width={360} height={260}>{view()}</Window>);
}

async function node(app: HeadlessApp, id: string) {
  return (await app.inspect()).nodes.find(candidate => candidate.id === id);
}

async function text(app: HeadlessApp, id: string): Promise<string | undefined> {
  return (await node(app, id))?.text;
}

async function click(app: HeadlessApp, id: string): Promise<void> {
  const target = await node(app, id);
  if (!target) throw new Error(`no node ${id} to click`);
  app.debug({ type: "input", action: "move", x: target.x + target.width / 2, y: target.y + target.height / 2 });
  app.debug({ type: "input", action: "down", clickCount: 1 });
  app.debug({ type: "input", action: "up" });
  await app.settle();
}

/** A screen with state of its own: a click count that lives as long as its component instance. */
const Counter = component((_props: { name: string }) => {
  let count = 0;
  return ({ name }) => (
    <Column gap={4}>
      <Text id={`${name}-count`}>{`${name} ${count}`}</Text>
      <Button id={`${name}-inc`} onClick={() => count++}>More</Button>
    </Column>
  );
});

const counter = (name: string) => () => <Counter name={name} />;

export const scenarios: Scenario[] = [
  {
    name: "guards run in order: beforeLeave innermost first, global, beforeEnter outermost first; a shared layout runs none",
    async run() {
      const log: string[] = [];
      const guard = (name: string): NavigationGuard => (to, from) => { log.push(`${name} ${from?.path}>${to.path}`); };
      const router = createStackRouter({
        routes: {
          home: route("/", screen("home"), { beforeLeave: guard("leave home") }),
          admin: route("/admin", screen("admin"), {
            beforeEnter: guard("enter admin"),
            beforeLeave: guard("leave admin"),
            children: {
              users: route("users", screen("users"), { beforeEnter: guard("enter users"), beforeLeave: guard("leave users") }),
              audit: route("audit", screen("audit"), { beforeEnter: guard("enter audit") }),
            },
          }),
        },
      });
      router.beforeEach(guard("global"));
      router.navigate("/admin/users");
      equal(log, ["leave home />/admin/users", "global />/admin/users", "enter admin />/admin/users", "enter users />/admin/users"], "into a layout");
      log.length = 0;
      router.navigate("/admin/audit");
      equal(log, ["leave users /admin/users>/admin/audit", "global /admin/users>/admin/audit", "enter audit /admin/users>/admin/audit"], "within the layout");
      log.length = 0;
      router.pop();
      equal(log, ["global /admin/audit>/admin/users", "enter users /admin/audit>/admin/users"], "a pop enters the screen below");
      log.length = 0;
      router.pop();
      equal(log, ["leave users /admin/users>/", "leave admin /admin/users>/", "global /admin/users>/"], "out of the layout");
      equal(router.route.path, "/", "where it ended");
    },
  },
  {
    name: "a guard cancels with false and redirects with a path; listeners hear only what committed",
    async run() {
      let signedIn = false;
      const changes: string[] = [];
      const router = createStackRouter({
        routes: {
          home: route("/", screen("home")),
          login: route("/login", screen("login")),
          account: route("/account", screen("account"), { beforeEnter: () => signedIn || "/login" }),
          editor: route("/editor", screen("editor"), { beforeLeave: () => false }),
        },
      });
      router.subscribe(change => changes.push(`${change.action} ${change.to.path}`));
      router.navigate("/account");
      equal(paths(router.stack), ["/", "/login"], "redirected to /login");
      const settled = await router.settled();
      equal([settled?.status, settled?.to.path], ["done", "/login"], "the last navigation is the redirect's");
      signedIn = true;
      router.navigate("/account", { replace: true });
      equal(paths(router.stack), ["/", "/account"], "allowed once signed in");
      router.push("editor");
      equal(router.back(), true, "back started");
      equal(router.route.path, "/editor", "beforeLeave false keeps the screen");
      equal((await router.settled())?.status, "cancelled", "outcome of the cancelled pop");
      equal(router.canGoForward(), false, "a cancelled pop leaves no forward entry");
      equal(changes, ["push /login", "replace /account", "push /editor"], "changes heard");
    },
  },
  {
    name: "async guards: the route changes once they resolve; a newer navigation supersedes a pending one",
    async run() {
      const answers: { resolve: (value: boolean) => void; navigation: Navigation }[] = [];
      const router = createStackRouter({
        routes: {
          home: route("/", screen("home")),
          slow: route("/slow/:n", screen("slow"), {
            beforeEnter: (_to, _from, navigation) => {
              const answer = deferred<boolean>();
              answers.push({ resolve: answer.resolve, navigation });
              return answer.promise;
            },
          }),
          fast: route("/fast", screen("fast")),
        },
      });
      let updates = 0;
      router.attach({ update: () => updates++ });
      router.navigate("/slow/1");
      equal(router.route.path, "/", "unchanged while the guard waits");
      equal(router.pending?.to.path, "/slow/1", "pending navigation");
      answers[0]!.resolve(true);
      equal((await router.settled())?.status, "done", "outcome");
      equal(router.route.path, "/slow/1", "committed after the guard resolved");
      equal(updates, 1, "renders after the async commit");

      router.navigate("/slow/2");
      router.navigate("/fast");
      equal(answers[1]!.navigation.signal.aborted, true, "a signal first read after the navigation was superseded is aborted");
      equal(router.route.path, "/fast", "the newer navigation committed");
      answers[1]!.resolve(true);
      await router.settled();
      equal(paths(router.stack), ["/", "/slow/1", "/fast"], "the late answer changes nothing");

      router.navigate("/slow/3");
      const signal = answers[2]!.navigation.signal;
      equal(signal.aborted, false, "a pending navigation's signal");
      router.navigate("/slow/4");
      equal(signal.aborted, true, "a signal read while pending aborts when the navigation is superseded");
      answers[3]!.resolve(true);
      answers[2]!.resolve(true);
      await router.settled();
      equal(paths(router.stack), ["/", "/slow/1", "/fast", "/slow/4"], "only the newest of two pending navigations");
    },
  },
  {
    name: "a guard that throws fails the navigation and reaches onError",
    async run() {
      const errors: string[] = [];
      const router = createStackRouter({
        onError: error => errors.push((error as Error).message),
        routes: {
          home: route("/", screen("home")),
          broken: route("/broken", screen("broken"), { beforeEnter: async () => { throw new Error("no access"); } }),
        },
      });
      router.navigate("/broken");
      const outcome = await router.settled();
      equal([outcome?.status, router.route.path, errors], ["failed", "/", ["no access"]], "failed navigation");
    },
  },
  {
    name: "history: back, forward and go keep a correct stack through replace, cancellations and new pushes",
    async run() {
      let blockLeave = false;
      const events: string[] = [];
      const router = createStackRouter({
        routes: {
          a: route("/", screen("a")),
          b: route("/b", screen("b")),
          c: route("/c", screen("c"), { beforeLeave: () => !blockLeave }),
          d: route("/d", screen("d")),
          e: route("/e", screen("e")),
        },
      });
      router.subscribe((change: RouteChange) => events.push(`${change.action}:${change.direction} ${change.from?.path}>${change.to.path}`));
      router.push("b");
      router.push("c");
      router.push("d");
      equal(router.go(-2), true, "go(-2)");
      equal([paths(router.stack), paths(router.forwardStack)], [["/", "/b"], ["/c", "/d"]], "after go(-2)");
      equal(router.forward(), true, "forward");
      equal([paths(router.stack), paths(router.forwardStack)], [["/", "/b", "/c"], ["/d"]], "after forward");
      blockLeave = true;
      router.forward();
      router.back();
      equal([paths(router.stack), paths(router.forwardStack)], [["/", "/b", "/c"], ["/d"]], "cancelled forward and back change nothing");
      blockLeave = false;
      router.replace("e");
      equal([paths(router.stack), paths(router.forwardStack)], [["/", "/b", "/e"], ["/d"]], "replace keeps the forward entries");
      router.go(1);
      equal(router.route.path, "/d", "go(1)");
      router.pop(3);
      equal([paths(router.stack), paths(router.forwardStack)], [["/"], ["/b", "/e", "/d"]], "pop(3)");
      router.push("c");
      equal([paths(router.stack), router.canGoForward(), router.forward(), router.go(0)], [["/", "/c"], false, false, false], "a push clears forward");
      equal(events, [
        "push:forward />/b", "push:forward /b>/c", "push:forward /c>/d", "pop:back /d>/b", "forward:forward /b>/c",
        "replace:none /c>/e", "forward:forward /e>/d", "pop:back /d>/", "push:forward />/c",
      ], "navigation events (action, direction, from, to)");
    },
  },
  {
    name: "tabs: guards run on tab switches and navigate across tabs; a tab's stack has forward history",
    async run() {
      const log: string[] = [];
      let locked = true;
      const tabs = createTabRouter({
        tabs: {
          feed: { routes: { feed: route("/", screen("feed"), { beforeLeave: () => { log.push("leave feed"); } }), post: route("/post/:id", screen("post")) } },
          me: { routes: { me: route("/me", screen("me"), { beforeEnter: () => { log.push("enter me"); return !locked; } }) } },
        },
      });
      const directions: string[] = [];
      tabs.subscribe(change => directions.push(`${change.action}:${change.direction}`));
      tabs.beforeEach(() => { log.push("global"); });
      tabs.select("me");
      equal([tabs.active, log], ["feed", ["leave feed", "global", "enter me"]], "a guard cancels a tab switch");
      locked = false;
      tabs.navigate("/me");
      equal(tabs.active, "me", "navigate switches once allowed");
      tabs.back();
      equal(tabs.active, "feed", "back returns to the initial tab");
      tabs.navigate("/post/1");
      tabs.back();
      equal([tabs.canGoForward(), tabs.forward(), tabs.route.path], [true, true, "/post/1"], "forward in the active tab");
      equal(directions, ["tab:forward", "tab:back", "push:forward", "pop:back", "forward:forward"], "directions");
    },
  },
  {
    name: "nested routes: layouts with outlets, inherited params, index and per-level not-found routes, relative links",
    async run() {
      const UserLayout = component(() => {
        let opened = 0;
        return () => {
          const params = useParams<{ id: string }>();
          return (
            <Column style={{ flex: 1 }}>
              <Text id="layout">{`User ${params.id} keys ${Object.keys(params).join(",")} opened ${opened}`}</Text>
              <Button id="layout-inc" onClick={() => opened++}>Open</Button>
              <Link id="to-post" to="./posts/7">Post 7</Link>
              <Outlet />
            </Column>
          );
        };
      });
      function Post() {
        const params = useParams<{ id: string; postId: string }>();
        return (
          <Column>
            <Text id="post">{`Post ${params.postId} of ${params.id} as ${useRoute().name}`}</Text>
            <Link id="to-next" to="../8">Next</Link>
          </Column>
        );
      }
      const router = createStackRouter({
        routes: {
          home: route("/", screen("home")),
          users: route("/users/:id", () => <UserLayout />, {
            title: "User",
            children: {
              overview: route("", screen("overview")),
              posts: route("posts/:postId", () => <Post />, { title: r => `Post ${r.params.postId}` }),
              missing: route("*", screen("user-missing")),
            },
          }),
          notFound: route("*", screen("not-found")),
        },
      });
      const user = router.push("users", { id: "42" });
      equal([user.name, user.path, router.href("users", { id: "1" }), router.href("users.posts", { id: "1", postId: "2" })],
        ["users.overview", "/users/42", "/users/1", "/users/1/posts/2"], "a layout's name opens its index route");
      equal(user.matches.map(level => [level.name, level.path, level.params]), [["users", "/users/42", { id: "42" }], ["users.overview", "/users/42", { id: "42" }]], "matches");
      equal([router.match("/users/1/zzz")?.name, router.match("/zzz")?.name], ["users.missing", "notFound"], "not-found per level");
      equal(router.title(), "User", "a child without a title takes its layout's");
      const app = await open(() => <RouterView router={router} />);
      try {
        router.attach(app);
        equal([await text(app, "layout"), await text(app, "overview")], ["User 42 keys id opened 0", "overview"], "layout and index");
        await click(app, "layout-inc");
        await click(app, "to-post");
        equal(router.route.path, "/users/42/posts/7", "a relative link resolves against the layout's path");
        equal([await text(app, "post"), await text(app, "layout")], ["Post 7 of 42 as users.posts", "User 42 keys id opened 1"], "child params and the layout kept");
        equal(router.title(), "Post 7", "the child's title");
        await click(app, "to-next");
        equal(router.route.path, "/users/42/posts/8", "../ goes up one segment");
        router.navigate("/users/42/nope");
        await app.settle();
        equal([await text(app, "layout"), await text(app, "user-missing")], ["User 42 keys id opened 1", "user-missing"], "the layout's not-found inside it");
        router.navigate("/nope");
        await app.settle();
        equal([await node(app, "layout"), await text(app, "not-found")], [undefined, "not-found"], "the top level's not-found");
      } finally {
        app.close();
      }
    },
  },
  {
    name: "keep-alive: a hidden screen keeps its state and scroll position; without it the screen starts over",
    async run() {
      for (const keepAlive of [true, false]) {
        const Home = component(() => {
          let count = 0;
          return () => (
            <Column style={{ flex: 1 }}>
              <Text id="home-count">{`home ${count}`}</Text>
              <Button id="home-inc" onClick={() => count++}>More</Button>
              <Scroll id="list" style={{ height: 120 }}>
                {Array.from({ length: 40 }, (_, index) => <Text key={index} style={{ height: 20 }}>{`Row ${index}`}</Text>)}
              </Scroll>
            </Column>
          );
        });
        const router = createStackRouter({ keepAlive, routes: { home: route("/", () => <Home />), detail: route("/detail", screen("detail")) } });
        const app = await open(() => <RouterView router={router} />);
        try {
          router.attach(app);
          await click(app, "home-inc");
          await click(app, "home-inc");
          const list = (await node(app, "list"))!;
          app.debug({ type: "input", action: "move", x: list.x + list.width / 2, y: list.y + list.height / 2 });
          app.debug({ type: "input", action: "wheel", deltaY: 200 });
          await app.settle();
          const scrolled = (await node(app, "list"))!.scroll;
          if (!(scrolled > 0)) throw new Error(`the list did not scroll (${scrolled})`);
          router.push("detail");
          await app.settle();
          equal(await text(app, "detail"), "detail", `${keepAlive}: detail shown`);
          router.pop();
          await app.settle();
          equal([await text(app, "home-count"), (await node(app, "list"))!.scroll], keepAlive ? ["home 2", scrolled] : ["home 0", 0], `keepAlive ${keepAlive}: home after back`);
        } finally {
          app.close();
        }
      }
    },
  },
  {
    name: "keep-alive: exclude, max with least recently shown evicted first, and forward entries kept",
    async run() {
      const cases: { options: KeepAliveOptions; expected: string[] }[] = [
        { options: { max: 1 }, expected: ["c 1", "b 1", "a 0", "b 1"] },
        { options: { exclude: "b" }, expected: ["c 1", "b 0", "a 1", "b 0"] },
        { options: { include: ["a", "c"] }, expected: ["c 1", "b 0", "a 1", "b 0"] },
      ];
      for (const { options, expected } of cases) {
        const router = createStackRouter({ keepAlive: options, routes: { a: route("/", counter("a")), b: route("/b", counter("b")), c: route("/c", counter("c")) } });
        const app = await open(() => <RouterView router={router} />);
        const seen: string[] = [];
        try {
          router.attach(app);
          await click(app, "a-inc");
          router.push("b");
          await app.settle();
          await click(app, "b-inc");
          router.push("c");
          await app.settle();
          await click(app, "c-inc");
          router.pop();
          await app.settle();
          router.forward();
          await app.settle();
          seen.push((await text(app, "c-count"))!);
          router.pop();
          await app.settle();
          seen.push((await text(app, "b-count"))!);
          router.pop();
          await app.settle();
          seen.push((await text(app, "a-count"))!);
          router.forward();
          await app.settle();
          seen.push((await text(app, "b-count"))!);
          equal(seen, expected, `keepAlive ${JSON.stringify(options)}`);
        } finally {
          app.close();
        }
      }
    },
  },
  {
    name: "keep-alive with a slide transition: the screen a push hides animates out and stays mounted",
    async run() {
      const router = createStackRouter({ id: "kept", keepAlive: true, transition: "slide", routes: { a: route("/", counter("a")), b: route("/b", counter("b")) } });
      const app = await open(() => <RouterView router={router} />);
      try {
        router.attach(app);
        await click(app, "a-inc");
        const a = `kept-screen-${router.route.key}`;
        router.push("b");
        await app.settle();
        const b = `kept-screen-${router.route.key}`;
        await app.advanceMotion(110);
        const [aMid, bMid] = [(await node(app, a))!.x, (await node(app, b))!.x];
        if (!(aMid < 0 && bMid > 0 && bMid < 48)) throw new Error(`mid-transition x: a ${aMid}, b ${bMid}`);
        await app.advanceMotion(400);
        await app.settle();
        equal([(await node(app, a))?.x, (await node(app, b))?.x], [-48, 0], "after the transition: the hidden screen is still mounted");
        router.pop();
        await app.settle();
        await app.advanceMotion(400);
        await app.settle();
        equal([await text(app, "a-count"), (await node(app, a))?.x], ["a 1", 0], "back: the kept screen with its state");
      } finally {
        app.close();
      }
    },
  },
  {
    name: "keep-alive with a slide transition: a popped screen it leaves out goes once its exit ends",
    async run() {
      const router = createStackRouter({ id: "out", keepAlive: { exclude: ["b"] }, transition: "slide", routes: { a: route("/", counter("a")), b: route("/b", counter("b")) } });
      const app = await open(() => <RouterView router={router} />);
      try {
        router.attach(app);
        router.push("b");
        await app.settle();
        const b = `out-screen-${router.route.key}`;
        await app.advanceMotion(400);
        await app.settle();
        router.pop();
        await app.settle();
        await app.advanceMotion(50);
        equal((await node(app, b)) !== undefined, true, "while its exit runs");
        await app.advanceMotion(400);
        await app.settle();
        equal(await node(app, b), undefined, "once its exit ended");
      } finally {
        app.close();
      }
    },
  },
  {
    name: "keep-alive: onActivated and onDeactivated run as a kept screen hides and shows, also across tabs",
    async run() {
      const log: string[] = [];
      const Tracked = component((props: { name: string }) => {
        onActivated(() => log.push(`activated ${props.name}`));
        onDeactivated(() => log.push(`deactivated ${props.name}`));
        return ({ name }) => <Text id={name}>{name}</Text>;
      });
      const tracked = (name: string) => (_props: ScreenProps) => <Tracked name={name} />;
      const tabs = createTabRouter({
        id: "hooks",
        keepAlive: true,
        tabs: {
          one: { routes: { home: route("/", tracked("home")), item: route("/item", tracked("item")) } },
          two: { routes: { other: route("/other", tracked("other")) } },
        },
      });
      const app = await open(() => <TabRouterView router={tabs} />);
      try {
        tabs.attach(app);
        equal(log, [], "no hook on the first mount");
        tabs.navigate("/item");
        await app.settle();
        tabs.back();
        await app.settle();
        tabs.select("two");
        await app.settle();
        tabs.select("one");
        await app.settle();
        equal(log, [
          "deactivated home", "deactivated item", "activated home", "deactivated home", "deactivated other", "activated home",
        ], "hooks: push, back, tab switch and back");
        await click(app, "hooks-tab-two");
        equal(log.slice(6), ["deactivated home", "activated other"], "a kept tab screen activates on a tab bar click");
      } finally {
        app.close();
      }
    },
  },
  {
    name: "a route's screen is mounted once: another entry of it drops the kept one and does not animate it out under the new one",
    async run() {
      const variants = [{ keepAlive: true, transition: "none" }, { keepAlive: false, transition: "slide" }, { keepAlive: true, transition: "slide" }] as const;
      for (const { keepAlive, transition } of variants) {
        const what = `keepAlive ${keepAlive}, ${transition}`;
        const router = createStackRouter({
          keepAlive,
          transition,
          routes: { home: route("/", counter("home")), person: route("/people/:id", ({ params }) => <Text id="person">{`person ${params.id}`}</Text>) },
        });
        const app = await open(() => <RouterView router={router} />);
        try {
          router.attach(app);
          await click(app, "home-inc");
          router.push("person", { id: "1" });
          await app.settle();
          router.push("person", { id: "2" });
          await app.settle();
          equal(await text(app, "person"), "person 2", `${what}: right after the push`);
          await app.advanceMotion(400);
          await app.settle();
          equal(await text(app, "person"), "person 2", `${what}: after the transition`);
          router.pop();
          await app.settle();
          await app.advanceMotion(400);
          await app.settle();
          equal(await text(app, "person"), "person 1", `${what}: back`);
          router.pop();
          await app.settle();
          await app.advanceMotion(400);
          await app.settle();
          equal(await text(app, "home-count"), keepAlive ? "home 1" : "home 0", `${what}: other screens are still kept`);
        } finally {
          app.close();
        }
      }
    },
  },
  {
    name: "kept screens are hidden whole: nothing in them paints, not even what sets visibility visible, or takes focus or a click",
    async run() {
      // Its counter sits where the shown screen's does, in a frame drawn over it.
      const Loud = () => (
        <Column style={{ flex: 1 }}>
          <Counter name="loud" />
          <Column style={{ height: 120, background: "#ff00ff", visibility: "visible" }} />
        </Column>
      );
      const magenta = (app: HeadlessApp) => {
        const { rgba } = app.pixels();
        let count = 0;
        for (let index = 0; index < rgba.length; index += 4) if (rgba[index]! > 200 && rgba[index + 1]! < 60 && rgba[index + 2]! > 200) count++;
        return count;
      };
      // The second leaves opacity alone on exit: the popped screen, kept over the one shown while
      // its exit runs, turns transparent once it ends.
      const transitions = ["none", { push: { enter: { left: 360, right: -360 }, exit: { left: -24, right: 24 } } }] as const;
      for (const transition of transitions) {
        const what = typeof transition === "string" ? transition : "parallax";
        const router = createStackRouter({ keepAlive: true, transition, routes: { quiet: route("/", counter("quiet")), loud: route("/loud", Loud) } });
        const app = await open(() => <RouterView router={router} />);
        const step = async (move: () => unknown) => {
          move();
          await app.settle();
          await app.advanceMotion(400);
          await app.settle();
        };
        try {
          router.attach(app);
          await step(() => router.push("loud"));
          if (!(magenta(app) > 0)) throw new Error(`${what}: the shown screen paints no magenta`);
          await step(() => router.pop());
          equal([await text(app, "quiet-count"), magenta(app)], ["quiet 0", 0], `${what}: the kept screen after back`);
          // Tab twice: the shown screen's button is the only one to focus, so focus stays on it.
          app.debug({ type: "input", action: "key", text: "Tab" });
          app.debug({ type: "input", action: "key", text: "Tab" });
          await app.settle();
          const focused = (await app.inspect()).focused;
          await click(app, "quiet-inc");
          equal(
            [focused, await text(app, "quiet-count"), await text(app, "loud-count")],
            ["quiet-inc", "quiet 1", "loud 0"],
            `${what}: Tab and a click reach the shown screen only`,
          );
          await step(() => router.forward());
          if (!(magenta(app) > 0)) throw new Error(`${what}: the kept screen paints once shown again`);
        } finally {
          app.close();
        }
      }
    },
  },
  {
    name: "a kept screen's open modal, painted in a layer of its own, is hidden with it",
    async run() {
      const router = createStackRouter({
        keepAlive: true,
        routes: {
          dialog: route("/", () => <Modal id="kept-modal" open title="Kept"><Text>inside</Text></Modal>),
          blue: route("/blue", () => <Column style={{ flex: 1, background: "#0000ff" }} />),
        },
      });
      const app = await open(() => <RouterView router={router} />);
      const centre = () => {
        const { rgba, width, height } = app.pixels();
        const at = (Math.floor(height / 2) * width + Math.floor(width / 2)) * 4;
        return [rgba[at], rgba[at + 1], rgba[at + 2]];
      };
      const step = async (move: () => unknown) => {
        move();
        await app.settle();
        await app.advanceMotion(400);
        await app.settle();
      };
      try {
        router.attach(app);
        await step(() => {});
        const shown = centre();
        await step(() => router.push("blue"));
        equal([(await node(app, "kept-modal")) !== undefined, centre()], [true, [0, 0, 255]], "the shown screen over the kept one's modal");
        await step(() => router.back());
        equal(centre(), shown, "the modal shows again with its screen");
      } finally {
        app.close();
      }
    },
  },
  {
    name: "the first route runs its guards: RouterView shows `pending` while an async one waits; a redirect takes its place",
    async run() {
      const answer = deferred<boolean>();
      const log: string[] = [];
      const router = createStackRouter({
        beforeEach: (to, from) => { log.push(`global ${from?.path ?? "none"}>${to.path}`); },
        routes: { home: route("/", screen("home"), { beforeEnter: () => answer.promise }), other: route("/other", screen("other")) },
      });
      equal([router.stack.length, router.pending?.to.path, log], [0, "/", ["global none>/"]], "waiting on the guard");
      const app = await open(() => <RouterView router={router} pending={<Text id="loading">loading</Text>} />);
      try {
        router.attach(app);
        equal([await text(app, "loading"), await node(app, "home")], ["loading", undefined], "pending shown");
        answer.resolve(true);
        equal((await router.settled())?.status, "done", "outcome");
        await app.settle();
        equal([await node(app, "loading"), await text(app, "home"), paths(router.stack)], [undefined, "home", ["/"]], "the first route once allowed");
      } finally {
        app.close();
      }
      const redirected = createStackRouter({
        initial: "/admin",
        routes: { home: route("/", screen("home")), login: route("/login", screen("login")), admin: route("/admin", screen("admin"), { beforeEnter: () => "/login" }) },
      });
      equal(paths(redirected.stack), ["/login"], "a redirect of the first route starts the stack there");
      const tabs = createTabRouter({
        tabs: {
          a: { routes: { a: route("/", screen("a"), { beforeEnter: () => "/b" }) } },
          b: { routes: { b: route("/b", screen("b")) } },
        },
      });
      equal([tabs.active, tabs.route.path], ["b", "/b"], "a tab router's first route redirected to another tab");
    },
  },
  {
    name: "back at the root cancels a navigation waiting on a guard; Android's back then stays in the app",
    async run() {
      const answer = deferred<boolean>();
      let signal: AbortSignal | undefined;
      const router = createStackRouter({
        backOnCloseRequest: "always",
        routes: {
          home: route("/", screen("home")),
          slow: route("/slow", screen("slow"), { beforeEnter: (_to, _from, navigation) => { signal = navigation.signal; return answer.promise; } }),
        },
      });
      router.push("slow");
      equal(router.pending?.to.path, "/slow", "waiting");
      let prevented = 0;
      router.onCloseRequest({ preventDefault() { prevented++; } });
      equal([prevented, router.pending, signal?.aborted, (await router.settled())?.status], [1, undefined, true, "cancelled"], "the close request cancelled the push");
      answer.resolve(true);
      await answer.promise;
      equal([paths(router.stack), router.back()], [["/"], false], "the late answer changes nothing; nothing left to cancel");
    },
  },
  {
    name: "a pop's redirect replaces the screen it was leaving",
    async run() {
      const router = createStackRouter({
        routes: {
          home: route("/", screen("home")),
          editor: route("/editor", screen("editor"), { beforeLeave: to => to.path === "/saved" || "/saved" }),
          saved: route("/saved", screen("saved")),
        },
      });
      router.push("editor");
      router.pop();
      equal([paths(router.stack), paths(router.forwardStack)], [["/", "/saved"], []], "the stack after the redirect");
    },
  },
  {
    name: "keepAlive: true keeps the 10 screens shown last",
    async run() {
      const routes: Record<string, ReturnType<typeof route>> = {};
      for (let index = 0; index < 12; index++) routes[`s${index}`] = route(`/s${index}`, counter(`s${index}`));
      const router = createStackRouter({ keepAlive: true, initial: "/s0", routes });
      const app = await open(() => <RouterView router={router} />);
      try {
        router.attach(app);
        for (let index = 0; index < 12; index++) {
          await click(app, `s${index}-inc`);
          if (index < 11) {
            router.navigate(`/s${index + 1}`);
            await app.settle();
          }
        }
        router.pop(10);
        await app.settle();
        const s1 = await text(app, "s1-count");
        router.pop();
        await app.settle();
        equal([s1, await text(app, "s0-count")], ["s1 1", "s0 0"], "the 11th screen kept was dropped");
      } finally {
        app.close();
      }
    },
  },
];
