import type { VNode } from "@tarve/core";
import { attachBack, closeRequestBack, requestRender, type AttachOptions, type BackOnCloseRequest, type CloseRequestEvent, type RouterApp } from "./back";
import { setDefaultRouter } from "./context";
import { KeepAlive, setKeepAlive } from "./keep-alive";
import { navigationGuards, Navigations, type Located } from "./navigation";
import { buildPath, compilePath, matchPath, parseLocation, pickParams, rankPaths, type CompiledPath, type PathParams } from "./path";
import {
  resolveTransition, type KeepAliveOptions, type NavigateOptions, type Navigation, type NavigationDirection, type NavigationGuard, type Navigator,
  type ResolvedTransition, type Route, type RouteAction, type RouteChange, type RouteLevel, type RouterTransition,
} from "./types";

export interface ScreenProps<Params = Record<string, string>> {
  /** The route shown: for a layout, the route its `<Outlet />` shows. */
  route: Route<string, Params>;
  /** The params of this screen's path: a child route also gets its layouts'. */
  params: Params;
  /** The stack this screen belongs to. */
  router: StackRouter<any>;
}

export type Screen<Params = any> = (props: ScreenProps<Params>) => VNode;

export interface RouteDefinition<P extends string = string, C extends RouteMap = RouteMap> {
  path: P;
  screen: Screen<any>;
  /** A title for headers and tab bars; a child route without one takes its layout's. */
  title?: string | ((route: Route) => string);
  /** Overrides the router's transition when this route enters or leaves. */
  transition?: RouterTransition;
  /**
   * Routes shown by this screen's `<Outlet />`, their paths relative to this one: `""` is the
   * index route (shown at this path), `"*"` this level's not-found.
   */
  children?: C;
  /** Runs before a navigation shows this route (or, for a layout, a route under it) while it was not shown. */
  beforeEnter?: NavigationGuard | readonly NavigationGuard[];
  /** Runs before a navigation stops showing it: a pop, a replace, a push over it, a tab switch. */
  beforeLeave?: NavigationGuard | readonly NavigationGuard[];
}

/** A route definition whose screen props are typed from the path: `route("/users/:id", ({ params }) => …)`. */
export function route<const P extends string, const C extends RouteMap = {}>(
  path: P,
  screen: Screen<PathParams<P>>,
  extra: Omit<RouteDefinition<P, C>, "path" | "screen"> = {},
): RouteDefinition<P, C> {
  return { ...extra, path, screen };
}

export type RouteMap = Record<string, RouteDefinition<string, any>>;
/** Levels of nesting the types follow (the router itself has no limit). */
type Depth = [never, 0, 1, 2, 3, 4, 5];
/** Every route of a map, children too: `[name, path]`, names joined with `.`, paths with their layouts'. */
type FlatRoutes<R, Prefix extends string, Base extends string, D extends number> = [D] extends [never] ? never : {
  [K in keyof R & string]: R[K] extends { path: infer P extends string }
    ? [`${Prefix}${K}`, `${Base}${P}`]
      | (R[K] extends { children?: infer C extends RouteMap } ? (string extends keyof C ? never : FlatRoutes<C, `${Prefix}${K}.`, `${Base}${P}/`, Depth[D]>) : never)
    : never;
}[keyof R & string];
type Flat<R extends RouteMap> = FlatRoutes<R, "", "", 6>;
/** Route names, a child's after its layout's: `"settings"`, `"settings.profile"`. */
export type RouteName<R extends RouteMap> = Extract<Flat<R>[0], string>;
/** The full path of a route: its layouts' paths and its own. */
export type PathOf<R extends RouteMap, K extends string> = Extract<Extract<Flat<R>, [K, string]>[1], string>;
export type ParamsOf<R extends RouteMap, K extends RouteName<R>> = PathParams<PathOf<R, K>>;
export type RouteOf<R extends RouteMap> = { [K in RouteName<R>]: Route<K, ParamsOf<R, K>> }[RouteName<R>];
/** Params are required exactly when the path has a required `:param`. */
export type ParamsArgs<P> = {} extends P ? [params?: P, options?: NavigateOptions] : [params: P, options?: NavigateOptions];

export interface StackRouterOptions<R extends RouteMap> {
  routes: R;
  /** The root screen: a path (`"/"`) or a route name. Default: the first route. */
  initial?: string;
  /** Default `"none"`. */
  transition?: RouterTransition;
  /** See `BackOnCloseRequest`. Default `"android"`. */
  backOnCloseRequest?: BackOnCloseRequest;
  /** Called after every change. */
  onChange?: (change: RouteChange<RouteOf<R>>) => void;
  /** Guards for every navigation from the first route on: `beforeEach()` adds them after it. */
  beforeEach?: NavigationGuard | readonly NavigationGuard[];
  /**
   * Screens a navigation hides stay mounted (their state and scroll survive) while back or forward
   * can show them again, at most 10 unless `max` says. A route's screen is mounted once at a time:
   * showing another entry of it (`/users/2` over `/users/1`) drops the kept one. Default off: only
   * the screen shown is mounted.
   */
  keepAlive?: boolean | KeepAliveOptions;
  /** A guard threw or rejected; default: `console.error`. */
  onError?: (error: unknown, navigation: Navigation) => void;
  /** Prefix of route keys and native ids; default `stack<n>`. */
  id?: string;
}

export interface RouteMatch<Name extends string = string> {
  name: Name;
  params: Record<string, string>;
  query: Record<string, string>;
  /** Matched through a `*` catch-all. */
  splat: boolean;
}

export interface StackRouter<R extends RouteMap = RouteMap> extends Navigator {
  readonly kind: "stack";
  readonly routes: R;
  /** The top of the stack: the screen on display. */
  readonly route: RouteOf<R>;
  /** Root first. */
  readonly stack: readonly RouteOf<R>[];
  /** Entries a back left, the next one first: `forward()` shows them again; a push clears them. */
  readonly forwardStack: readonly RouteOf<R>[];
  readonly lastChange: RouteChange<RouteOf<R>> | undefined;
  readonly transition: ResolvedTransition | undefined;
  /** Pushes a route; with a guard waiting, the entry it will show. */
  push<K extends RouteName<R>>(name: K, ...args: ParamsArgs<ParamsOf<R, K>>): Route<K, ParamsOf<R, K>>;
  replace<K extends RouteName<R>>(name: K, ...args: ParamsArgs<ParamsOf<R, K>>): Route<K, ParamsOf<R, K>>;
  /** Pops `count` entries (default 1), never the root, onto the forward stack; `false` when already at the root. */
  pop(count?: number): boolean;
  popToRoot(): boolean;
  /** Pushes back `count` entries (default 1) of the forward stack; `false` when it is empty. */
  forward(count?: number): boolean;
  navigate(to: string, options?: NavigateOptions): RouteOf<R> | undefined;
  /** The path of a route: `href("user", { id: 42 })` is `/users/42`. */
  href<K extends RouteName<R>>(name: K, ...args: ParamsArgs<ParamsOf<R, K>>): string;
  match(path: string): RouteMatch<RouteName<R>> | undefined;
  /** Replaces the whole stack with one root entry (default: the initial route). */
  reset(to?: string): void;
  definition(name: RouteName<R>): RouteDefinition;
  title(route?: Route): string | undefined;
  subscribe(listener: (change: RouteChange<RouteOf<R>>) => void): () => void;
}

let routerCount = 0;

function sameEntry(a: Route, name: string, path: string): boolean {
  return a.name === name && a.path === path;
}

/** Entries a `pop` or `forward` moves: whole ones, at least one (`Math.max(1, NaN)` would be NaN). */
function wholeCount(count: number): number {
  return count >= 1 ? Math.floor(count) : 1;
}

/** Internal: what a stack shares with the router owning it (a tab router's stacks share its). */
export interface StackHost {
  navigations: Navigations;
  keep: KeepAlive | undefined;
  /** The owner's guards, run before the stack's own `beforeEach` ones. */
  guards: readonly NavigationGuard[];
  /** Where guard redirects go. */
  redirect(to: string, replace: boolean, state: unknown): boolean;
  /** The stack changed; `notify` tells the stack's own listeners. */
  committed(stack: StackRouter, change: RouteChange, notify: (change: RouteChange) => void): void;
}

/** Internal: lets a tab router own stacks without each one becoming the default router. */
export const HOST = Symbol("tarve.router.host");

interface Level {
  name: string;
  definition: RouteDefinition;
  compiled: CompiledPath;
}

/** A push or replace worked out but not started. */
export interface Planned {
  route: Route;
  action: "push" | "replace";
}

/** The forward stack after a push, and what a push or tab switch removes: shared, read-only, never changed in place. */
export const NO_ROUTES: readonly never[] = Object.freeze([]);

interface StackInternals {
  located(route: Route): Located;
  /** Some route has `beforeEnter` or `beforeLeave`. */
  routeGuards: boolean;
  guards: readonly NavigationGuard[];
  /** What `navigate(to)` would do: `"top"` when `to` is shown already. */
  plan(to: string, options: NavigateOptions): Planned | "top" | undefined;
  /** Applies a plan without guards: the owner ran them. */
  commit(planned: Planned): void;
  /** Runs the guards of the first route: until they allow it, the stack is empty. */
  guardFirst(): void;
  /** The root the stack started with. */
  first: Route;
  /** Puts `first` back into a stack its guards left empty, as a tab switch shows it. */
  begin(): void;
}

const internals = new WeakMap<StackRouter<any>, StackInternals>();

export function stackInternals(stack: StackRouter<any>): StackInternals {
  return internals.get(stack)!;
}

/** A stack navigator: push/replace/pop screens, typed by the route map's paths. */
export function createStackRouter<const R extends RouteMap>(options: StackRouterOptions<R> & { [HOST]?: StackHost }): StackRouter<R> {
  const { routes } = options;
  if (Object.keys(routes).length === 0) throw new Error("createStackRouter needs at least one route");
  const id = options.id ?? `stack${++routerCount}`;
  /** Every route's levels by name, layouts too. */
  const chains = new Map<string, Level[]>();
  const definitions: Record<string, RouteDefinition> = Object.create(null);
  /** A layout's index route. */
  const indexes = new Map<string, string>();
  const candidates: { name: string; compiled: CompiledPath }[] = [];
  let routeGuards = false;

  function collect(map: RouteMap, prefix: string, parents: Level[]): void {
    for (const key of Object.keys(map)) {
      const definition = map[key]!;
      const name = prefix + key;
      if (chains.has(name)) throw new Error(`Two routes are named "${name}"`);
      const parent = parents[parents.length - 1];
      const compiled = compilePath(parent ? `${parent.compiled.pattern}/${definition.path}` : definition.path);
      const chain = [...parents, { name, definition, compiled }];
      chains.set(name, chain);
      definitions[name] = definition;
      if (definition.beforeEnter !== undefined || definition.beforeLeave !== undefined) routeGuards = true;
      const children = definition.children;
      if (children && Object.keys(children).length > 0) {
        if (compiled.splat) throw new Error(`The route "${name}" ends in "*": it cannot have children`);
        const index = Object.keys(children).find(child => compilePath(children[child]!.path).segments.length === 0);
        if (index !== undefined) indexes.set(name, `${name}.${index}`);
        else candidates.push({ name, compiled });
        collect(children, `${name}.`, chain);
      } else {
        candidates.push({ name, compiled });
      }
    }
  }
  collect(routes, "", []);
  const ranked = rankPaths(candidates);
  const transition = resolveTransition(options.transition);
  const listeners = new Set<(change: RouteChange<RouteOf<R>>) => void>();
  const apps = new Set<RouterApp>();
  const owner = options[HOST];
  const keep = owner ? owner.keep : options.keepAlive ? new KeepAlive(options.keepAlive === true ? {} : options.keepAlive) : undefined;
  const navigations = owner?.navigations ?? new Navigations(options.onError);
  const guards: NavigationGuard[] = options.beforeEach === undefined ? [] : typeof options.beforeEach === "function" ? [options.beforeEach] : [...options.beforeEach];
  let keyCount = 0;
  let entries: RouteOf<R>[] = [];
  let ahead: readonly RouteOf<R>[] = NO_ROUTES;
  let lastChange: RouteChange<RouteOf<R>> | undefined;

  const unknown = (name: string) => new Error(`Unknown route "${name}" (routes: ${[...chains.keys()].join(", ")})`);

  function levels(name: string): Level[] {
    const chain = chains.get(name);
    if (!chain) throw unknown(name);
    return chain;
  }

  function definition(name: string): RouteDefinition {
    const found = definitions[name];
    if (!found) throw unknown(name);
    return found;
  }

  /** A layout's name stands for its index route, down to a route that has none. */
  function leafOf(name: string): string {
    let leaf = name;
    for (let index = indexes.get(leaf); index !== undefined; index = indexes.get(leaf)) leaf = index;
    return leaf;
  }

  function entry(name: string, params: Record<string, string>, query: Record<string, string>, state: unknown): RouteOf<R> {
    const leaf = indexes.size > 0 ? leafOf(name) : name;
    const chain = levels(leaf);
    const last = chain[chain.length - 1]!;
    const path = buildPath(last.compiled, params, query);
    const own = { ...params };
    const matches: RouteLevel[] = [];
    for (let index = 0; index < chain.length - 1; index++) {
      const level = chain[index]!;
      matches.push({ name: level.name, pattern: level.compiled.pattern, path: buildPath(level.compiled, params), params: pickParams(level.compiled, params) });
    }
    // Params are encoded in the path: its first `?` starts the query.
    const cut = path.indexOf("?");
    matches.push({ name: leaf, pattern: last.compiled.pattern, path: cut < 0 ? path : path.slice(0, cut), params: own });
    const made: Route = {
      key: `${id}-${leaf}-${++keyCount}`,
      name: leaf,
      path,
      pattern: last.compiled.pattern,
      params: own,
      query: { ...query },
      ...(state !== undefined ? { state } : {}),
      matches,
    };
    return made as RouteOf<R>;
  }

  function stringParams(params: Record<string, unknown> | undefined): Record<string, string> {
    const out: Record<string, string> = {};
    for (const [key, value] of Object.entries(params ?? {})) if (value !== undefined) out[key] = String(value);
    return out;
  }

  function match(path: string): RouteMatch<RouteName<R>> | undefined {
    const location = parseLocation(path);
    for (const candidate of ranked) {
      const params = matchPath(candidate.compiled, location.pathname);
      if (params) return { name: candidate.name as RouteName<R>, params, query: location.query, splat: candidate.compiled.splat };
    }
    return undefined;
  }

  /** The screen shown: none only while the first route waits on a guard. */
  const top = (): RouteOf<R> => entries[entries.length - 1]!;

  const located = (route: Route): Located => ({ route, stackId: id, definition });

  function notify(change: RouteChange): void {
    options.onChange?.(change as RouteChange<RouteOf<R>>);
    for (const listener of [...listeners]) listener(change as RouteChange<RouteOf<R>>);
  }

  function commit(action: RouteAction, direction: NavigationDirection, from: RouteOf<R> | undefined, removed: readonly Route[]): void {
    const change: RouteChange<RouteOf<R>> = { action, direction, from, to: top(), removed: removed as readonly RouteOf<R>[], at: Date.now() };
    lastChange = change;
    navigations.done(change);
    if (owner) {
      owner.committed(router as unknown as StackRouter, change, notify);
      return;
    }
    const hooks = keep?.shown(from && { route: from, stack: router as unknown as StackRouter }, { route: change.to, stack: router as unknown as StackRouter });
    notify(change);
    hooks?.();
    requestRender(apps);
  }

  const redirect = owner
    ? owner.redirect
    : (target: string, replace: boolean, state: unknown) => router.navigate(target, { replace, ...(state !== undefined ? { state } : {}) }) !== undefined;

  /** A reset's redirect: the stack starts over there. */
  function resetTo(target: string): boolean {
    if (!match(target)) return false;
    router.reset(target);
    return true;
  }

  /** Runs the guards of a navigation to `to`; `apply(arg)` changes the stack and returns the entries that left it. */
  function start<A>(action: RouteAction, direction: NavigationDirection, to: RouteOf<R>, apply: (arg: A) => readonly Route[], arg: A): void {
    const from = entries.length > 0 ? top() : undefined;
    if (!routeGuards && guards.length === 0 && (!owner || owner.guards.length === 0) && !navigations.pending) {
      commit(action, direction, from, apply(arg));
      return;
    }
    guard(action, direction, from, to, apply, arg);
  }

  // Apart from `start`: a function that makes closures allocates their scope on every call.
  function guard<A>(action: RouteAction, direction: NavigationDirection, from: RouteOf<R> | undefined, to: RouteOf<R>, apply: (arg: A) => readonly Route[], arg: A): void {
    const global = owner && owner.guards.length > 0 ? [...owner.guards, ...guards] : guards;
    navigations.run({
      action,
      direction,
      from,
      to,
      guards: navigationGuards(from && located(from), located(to), global, routeGuards),
      commit: () => commit(action, direction, from, apply(arg)),
      redirect: action === "reset" ? resetTo : redirect,
      render: () => requestRender(apps),
    });
  }

  function guardFirst(): void {
    const global = owner ? owner.guards : guards;
    if (!routeGuards && global.length === 0) return;
    entries = [];
    let creating = true;
    navigations.run({
      action: "reset",
      direction: "none",
      from: undefined,
      to: first,
      guards: navigationGuards(undefined, located(first), global, routeGuards),
      commit: () => {
        entries = [first];
        // Allowed while the router is created, it starts there as it would without guards.
        if (!creating) commit("reset", "none", undefined, []);
      },
      // Where a redirect leads takes the first route's place.
      redirect: owner ? (target, _replace, state) => owner.redirect(target, true, state) : resetTo,
      render: () => requestRender(apps),
    });
    creating = false;
  }

  function initialEntry(to: string | undefined): RouteOf<R> {
    const target = to ?? options.initial ?? Object.keys(routes)[0]!;
    if (!target.startsWith("/") && chains.has(target)) {
      try {
        return entry(target, {}, {}, undefined);
      } catch (error) {
        throw new Error(`The initial route "${target}" needs params: pass \`initial\` as a path (${(error as Error).message})`);
      }
    }
    const found = match(target);
    if (!found) throw new Error(`No route matches the initial path "${target}"`);
    return entry(found.name, found.params, found.query, undefined);
  }

  // What each navigation does to the stack once its guards allow it; they return the entries that left.
  const applies = {
    push(made: Route): readonly Route[] {
      entries = [...entries, made as RouteOf<R>];
      ahead = NO_ROUTES;
      return NO_ROUTES;
    },
    replace(made: Route): readonly Route[] {
      const removed = entries.slice(-1);
      entries = [...entries.slice(0, -1), made as RouteOf<R>];
      return removed;
    },
    /** Down to `kept` entries: the popped ones go onto the forward stack. */
    pop(kept: number): readonly Route[] {
      const popped = entries.slice(kept);
      entries = entries.slice(0, kept);
      ahead = ahead.length === 0 ? popped : [...popped, ...ahead];
      // Removed top first; one entry's list can be the forward stack's (both are read-only).
      return popped.length === 1 ? popped : [...popped].reverse();
    },
    forward(moved: number): readonly Route[] {
      entries = [...entries, ...ahead.slice(0, moved)];
      ahead = ahead.slice(moved);
      return NO_ROUTES;
    },
    reset(made: Route): readonly Route[] {
      const removed = entries.slice().reverse();
      entries = [made as RouteOf<R>];
      ahead = NO_ROUTES;
      return removed;
    },
  };

  function run(action: "push" | "replace", made: RouteOf<R>): RouteOf<R> {
    start(action, action === "push" ? "forward" : "none", made, applies[action], made);
    return made;
  }

  function open(action: "push" | "replace", name: string, params: Record<string, string>, navigate: NavigateOptions = {}): RouteOf<R> {
    return run(action, entry(name, params, navigate.query ?? {}, navigate.state));
  }

  function plan(to: string, navigate: NavigateOptions): Planned | "top" | undefined {
    const found = match(to);
    if (!found) return undefined;
    const query = { ...found.query, ...navigate.query };
    const chain = levels(found.name);
    const path = buildPath(chain[chain.length - 1]!.compiled, found.params, query);
    // Navigating to the screen already on display changes nothing (a tab's root, a double click).
    if (entries.length > 0 && sameEntry(top(), found.name, path) && navigate.state === undefined) return "top";
    return { route: entry(found.name, found.params, query, navigate.state), action: navigate.replace ? "replace" : "push" };
  }

  const router: StackRouter<R> = {
    kind: "stack",
    id,
    routes,
    get route() { return top(); },
    get stack() { return entries; },
    get forwardStack() { return ahead; },
    get lastChange() { return lastChange; },
    get pending() { return navigations.pending; },
    transition,
    push(name, ...args) {
      return open("push", name, stringParams(args[0] as Record<string, unknown>), args[1]) as never;
    },
    replace(name, ...args) {
      return open("replace", name, stringParams(args[0] as Record<string, unknown>), args[1]) as never;
    },
    pop(count = 1) {
      const kept = Math.max(1, entries.length - wholeCount(count));
      if (kept >= entries.length) return false;
      start("pop", "back", entries[kept - 1]!, applies.pop, kept);
      return true;
    },
    popToRoot() {
      return router.pop(entries.length - 1);
    },
    forward(count = 1) {
      const moved = Math.min(ahead.length, wholeCount(count));
      if (moved === 0) return false;
      start("forward", "forward", ahead[moved - 1]!, applies.forward, moved);
      return true;
    },
    go(delta) {
      return delta < 0 ? router.pop(-delta) : delta > 0 ? router.forward(delta) : false;
    },
    canGoBack: () => entries.length > 1,
    canGoForward: () => ahead.length > 0,
    back: () => router.pop() || (entries.length > 0 && navigations.cancel()),
    navigate(to, navigate = {}) {
      const next = plan(to, navigate);
      return next === "top" ? top() : next && run(next.action, next.route as RouteOf<R>);
    },
    href(name, ...args) {
      const chain = levels(leafOf(name));
      return buildPath(chain[chain.length - 1]!.compiled, stringParams(args[0] as Record<string, unknown>), args[1]?.query);
    },
    match,
    reset(to) {
      const made = initialEntry(to);
      start("reset", "none", made, applies.reset, made);
    },
    definition,
    title(target = router.route) {
      if (!target) return undefined;
      const matches = target.matches;
      for (let level = matches.length - 1; level >= 0; level--) {
        const title = definition(matches[level]!.name).title;
        if (title !== undefined) return typeof title === "function" ? title(target) : title;
      }
      return undefined;
    },
    beforeEach(guard) {
      guards.push(guard);
      return () => {
        const index = guards.indexOf(guard);
        if (index >= 0) guards.splice(index, 1);
      };
    },
    settled: () => navigations.settled(),
    subscribe(listener) {
      listeners.add(listener);
      return () => { listeners.delete(listener); };
    },
    attach(app, attachOptions) {
      apps.add(app);
      const detach = attachBack(app, router, attachOptions);
      return () => { detach(); apps.delete(app); };
    },
    onCloseRequest: (event: CloseRequestEvent) => closeRequestBack(router, options.backOnCloseRequest ?? "android")(event),
    invalidate: () => requestRender(apps),
  };

  const first = initialEntry(undefined);
  internals.set(router, {
    located,
    routeGuards,
    guards,
    plan,
    commit: next => commit(next.action, next.action === "push" ? "forward" : "none", entries.length > 0 ? top() : undefined, applies[next.action](next.route)),
    guardFirst,
    first,
    begin: () => { if (entries.length === 0) entries = [first]; },
  });
  entries = [first];
  if (!owner) {
    setDefaultRouter(router, () => router as unknown as StackRouter);
    if (keep) setKeepAlive(router, keep);
    guardFirst();
  }
  return router;
}

export type { AttachOptions };
