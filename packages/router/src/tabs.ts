import { attachBack, closeRequestBack, requestRender, type BackOnCloseRequest, type RouterApp } from "./back";
import { setDefaultRouter } from "./context";
import { KeepAlive, setKeepAlive } from "./keep-alive";
import { navigationGuards, Navigations } from "./navigation";
import { createStackRouter, HOST, NO_ROUTES, stackInternals, type RouteMap, type RouteOf, type StackHost, type StackRouter } from "./stack";
import type { KeepAliveOptions, NavigateOptions, Navigation, NavigationDirection, NavigationGuard, Navigator, Route, RouteChange, RouterTransition } from "./types";

export interface TabDefinition<R extends RouteMap = RouteMap> {
  /** Label of the tab bar button; default: the tab's name. */
  title?: string;
  /** Drawn before the label (any VNode: an `<Icon>`, an `<Svg>`). */
  icon?: unknown;
  routes: R;
  /** The tab's root: a path or a route name. Default: its first route. */
  initial?: string;
  /** Default: the tab router's. */
  transition?: RouterTransition;
}

export type TabMap = Record<string, TabDefinition<any>>;
export type TabName<T extends TabMap> = keyof T & string;

/**
 * What back does at a tab's root. `"initialTab"` (default) returns to the first tab, as Android
 * apps do; `"history"` walks back through the tabs visited; `"none"` stops.
 */
export type TabBackBehavior = "initialTab" | "history" | "none";

export interface TabRouterOptions<T extends TabMap> {
  tabs: T;
  initialTab?: TabName<T>;
  backBehavior?: TabBackBehavior;
  /** Selecting the active tab again pops its stack to the root. Default true. */
  reselectToRoot?: boolean;
  transition?: RouterTransition;
  backOnCloseRequest?: BackOnCloseRequest;
  onChange?: (change: RouteChange) => void;
  /** Guards for every navigation from the first route on: `beforeEach()` adds them after it. */
  beforeEach?: NavigationGuard | readonly NavigationGuard[];
  /**
   * Keeps hidden screens mounted: another tab's, and those under a push or in the forward history,
   * at most 10 unless `max` says; a screen is mounted once at a time (see the stack router's). Default off.
   */
  keepAlive?: boolean | KeepAliveOptions;
  /** A guard threw or rejected; default: `console.error`. */
  onError?: (error: unknown, navigation: Navigation) => void;
  id?: string;
}

export interface TabRouter<T extends TabMap = TabMap> extends Navigator {
  readonly kind: "tabs";
  readonly definitions: T;
  readonly tabs: readonly TabName<T>[];
  readonly active: TabName<T>;
  readonly initialTab: TabName<T>;
  /** The active tab's stack, loosely typed (any tab's); `stack(name)` is typed per tab. */
  readonly current: StackRouter;
  /** The active tab's top route: a union over every tab's routes. */
  readonly route: { [K in TabName<T>]: RouteOf<T[K]["routes"]> }[TabName<T>];
  readonly lastChange: RouteChange | undefined;
  /** Whether it keeps hidden screens mounted (`keepAlive`): a view must not mount them again. */
  readonly keepsAlive: boolean;
  /** Each tab keeps its own stack while another one is shown. */
  stack<K extends TabName<T>>(name: K): StackRouter<T[K]["routes"]>;
  select(name: TabName<T>): void;
  title(name: TabName<T>): string;
  /** Matches `to` in the active tab first, then the others (a `*` catch-all only after every exact match) and switches to that tab. */
  navigate(to: string, options?: NavigateOptions & { tab?: TabName<T> }): Route | undefined;
}

let tabRouterCount = 0;

/** Tabs that each keep a stack: switching tabs keeps every tab's history. */
export function createTabRouter<const T extends TabMap>(options: TabRouterOptions<T>): TabRouter<T> {
  const names = Object.keys(options.tabs) as TabName<T>[];
  if (names.length === 0) throw new Error("createTabRouter needs at least one tab");
  const id = options.id ?? `tabs${++tabRouterCount}`;
  const initialTab = options.initialTab ?? names[0]!;
  if (!names.includes(initialTab)) throw new Error(`Unknown initial tab "${initialTab}"`);
  const backBehavior = options.backBehavior ?? "initialTab";
  const listeners = new Set<(change: RouteChange) => void>();
  const apps = new Set<RouterApp>();
  const stacks = new Map<string, StackRouter>();
  const navigations = new Navigations(options.onError);
  const keep = options.keepAlive ? new KeepAlive(options.keepAlive === true ? {} : options.keepAlive) : undefined;
  const guards: NavigationGuard[] = options.beforeEach === undefined ? [] : typeof options.beforeEach === "function" ? [options.beforeEach] : [...options.beforeEach];
  let active = initialTab;
  let visited: TabName<T>[] = [];
  let lastChange: RouteChange | undefined;

  function emit(change: RouteChange): void {
    lastChange = change;
    options.onChange?.(change);
    for (const listener of [...listeners]) listener(change);
  }

  const host: StackHost = {
    navigations,
    keep,
    guards,
    redirect: (to, replace, state) => router.navigate(to, { replace, ...(state !== undefined ? { state } : {}) }) !== undefined,
    committed(stack, change, notify) {
      // Only the shown tab's changes reach listeners: hidden tabs change only through `stack(name)`.
      if (stack === stacks.get(active)) {
        const hooks = keep?.shown(change.from && { route: change.from, stack }, { route: change.to, stack });
        notify(change);
        emit(change);
        hooks?.();
      } else {
        keep?.prune();
        notify(change);
      }
      requestRender(apps);
    },
  };

  for (const name of names) {
    const tab = options.tabs[name]!;
    const stack = createStackRouter({
      routes: tab.routes,
      ...(tab.initial !== undefined ? { initial: tab.initial } : {}),
      transition: tab.transition ?? options.transition ?? "none",
      id: `${id}-${name}`,
      [HOST]: host,
    }) as unknown as StackRouter;
    stacks.set(name, stack);
  }
  const routeGuards = names.some(name => stackInternals(stacks.get(name)!).routeGuards);

  function known(name: TabName<T>): StackRouter {
    const stack = stacks.get(name);
    if (!stack) throw new Error(`Unknown tab "${name}" (tabs: ${names.join(", ")})`);
    return stack;
  }

  function commitTab(name: TabName<T>, toStack: StackRouter, direction: NavigationDirection, before: (name: TabName<T>) => void): void {
    if (toStack.stack.length === 0) stackInternals(toStack).begin();
    before(name);
    const shown = stacks.get(active)!;
    active = name;
    // None while that tab's first route waits on a guard.
    const from = shown.route as Route | undefined;
    const change: RouteChange = { action: "tab", direction, from, to: toStack.route, removed: NO_ROUTES, at: Date.now() };
    navigations.done(change);
    const hooks = keep?.shown(from && { route: from, stack: shown }, { route: toStack.route, stack: toStack });
    emit(change);
    hooks?.();
    requestRender(apps);
  }

  /**
   * Shows tab `name` once the guards let it: `before(name)` runs first on commit (the visited list, a
   * push into the hidden stack), `to` is the route it will show, `extra` guards follow the router's.
   */
  function show(name: TabName<T>, before: (name: TabName<T>) => void, to?: Route, extra?: readonly NavigationGuard[]): void {
    const toStack = known(name);
    const direction = names.indexOf(name) > names.indexOf(active) ? "forward" : "back";
    if (!routeGuards && guards.length === 0 && (extra === undefined || extra.length === 0) && !navigations.pending) {
      commitTab(name, toStack, direction, before);
      return;
    }
    guardTab(name, toStack, direction, before, to, extra);
  }

  // Apart from `show`: a function that makes closures allocates their scope on every call.
  function guardTab(
    name: TabName<T>, toStack: StackRouter, direction: NavigationDirection, before: (name: TabName<T>) => void, to: Route | undefined,
    extra: readonly NavigationGuard[] | undefined,
  ): void {
    const fromStack = stacks.get(active)!;
    const from = fromStack.route as Route | undefined;
    const fromInternals = stackInternals(fromStack);
    const toInternals = stackInternals(toStack);
    // A tab whose first route its guards kept out shows that route.
    const target = to ?? (toStack.stack.length > 0 ? toStack.route : toInternals.first);
    navigations.run({
      action: "tab",
      direction,
      from,
      to: target,
      guards: navigationGuards(
        from && fromInternals.located(from), toInternals.located(target), extra !== undefined && extra.length > 0 ? [...guards, ...extra] : guards,
        fromInternals.routeGuards || toInternals.routeGuards,
      ),
      commit: () => commitTab(name, toStack, direction, before),
      redirect: host.redirect,
      render: () => requestRender(apps),
    });
  }

  /** Before tab `name` shows: back with `backBehavior: "history"` returns to the active one. */
  const remember = (name: TabName<T>) => { visited = [...visited.filter(tab => tab !== active && tab !== name), active]; };

  const router: TabRouter<T> = {
    kind: "tabs",
    id,
    definitions: options.tabs,
    tabs: names,
    initialTab,
    keepsAlive: keep !== undefined,
    get active() { return active; },
    get current() { return stacks.get(active)! as never; },
    get route() { return stacks.get(active)!.route as never; },
    get lastChange() { return lastChange; },
    get pending() { return navigations.pending; },
    stack(name) {
      return known(name) as never;
    },
    select(name) {
      if (name === active) {
        if (options.reselectToRoot !== false) stacks.get(active)!.popToRoot();
        return;
      }
      show(name, remember);
    },
    title(name) {
      return options.tabs[name]?.title ?? name;
    },
    canGoBack() {
      if (stacks.get(active)!.canGoBack()) return true;
      if (backBehavior === "history") return visited.length > 0;
      return backBehavior === "initialTab" && active !== initialTab;
    },
    back() {
      if (stacks.get(active)!.back()) return true;
      if (backBehavior === "history" && visited.length > 0) {
        show(visited[visited.length - 1]!, () => { visited = visited.slice(0, -1); });
        return true;
      }
      if (backBehavior === "initialTab" && active !== initialTab) {
        show(initialTab, () => { visited = []; });
        return true;
      }
      return false;
    },
    canGoForward: () => stacks.get(active)!.canGoForward(),
    forward: () => stacks.get(active)!.forward(),
    go: delta => stacks.get(active)!.go(delta),
    beforeEach(guard) {
      guards.push(guard);
      return () => {
        const index = guards.indexOf(guard);
        if (index >= 0) guards.splice(index, 1);
      };
    },
    settled: () => navigations.settled(),
    navigate(to, navigate = {}) {
      let target: TabName<T> | undefined = navigate.tab;
      if (target === undefined) {
        const order = [active, ...names.filter(name => name !== active)];
        const matches = order.map(name => ({ name, match: stacks.get(name)!.match(to) })).filter(item => item.match);
        target = (matches.find(item => !item.match!.splat) ?? matches[0])?.name;
      }
      if (target === undefined) return undefined;
      const stack = stacks.get(target);
      if (!stack) throw new Error(`Unknown tab "${target}"`);
      const { tab: _tab, ...rest } = navigate;
      if (target === active) return stack.navigate(to, rest);
      // One navigation: the hidden stack is filled on commit, then shown (one change for listeners, one render).
      const internal = stackInternals(stack);
      const plan = internal.plan(to, rest);
      if (!plan) return undefined;
      const route = plan === "top" ? stack.route : plan.route;
      show(target, plan === "top" ? remember : name => { remember(name); internal.commit(plan); }, route, internal.guards);
      return route;
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => { listeners.delete(listener); };
    },
    attach(app, attachOptions) {
      apps.add(app);
      const detach = attachBack(app, router, attachOptions);
      return () => { detach(); apps.delete(app); };
    },
    onCloseRequest: event => closeRequestBack(router, options.backOnCloseRequest ?? "android")(event),
    invalidate: () => requestRender(apps),
  };

  setDefaultRouter(router, () => stacks.get(active)!);
  if (keep) setKeepAlive(router, keep);
  stackInternals(stacks.get(initialTab)!).guardFirst();
  return router;
}
