/**
 * `@tarve/transitions/router`: transitions for `@tarve/router`. `routeTransitions(router)` follows
 * the router's changes for the direction of each one and lets the shared elements of
 * `<RouterView>` screens tell the screen shown from one going away; `<TransitionRouterView>`
 * is a `<RouterView>` whose screens, and tabs, move by a transition type in that direction.
 */
import { batch, renderDirection, signal, viewport, type MotionTransition, type VNode } from "@tarve/core";
import { jsx } from "@tarve/core/jsx-runtime";
import { RouterView, useRoute, useRouter, useStack, type RouteChange, type RouterTransition, type RouterViewProps, type StackRouter, type TabRouter } from "@tarve/router";
import { ContentTransition } from "./content";
import { DEFAULT_TIMING, moves, transitionSide, type TransitionAxis, type TransitionDirection, type TransitionType } from "./presets";
import { setOuterScope, type Scope, type ScopeState } from "./scope";

type AnyRouter = StackRouter<any> | TabRouter<any>;

export interface RouteTransitionOptions {
  /** Default `"slide"`. */
  type?: TransitionType;
  axis?: TransitionAxis;
  /** Default `DEFAULT_TIMING`. */
  transition?: MotionTransition;
}

export interface RouteTransitions {
  /**
   * The way the last change went: the change's own `direction` where the router gives one
   * (`back` is `backward`, `none` undefined), else `forward` after a push, a `forward` or a
   * switch to a tab further along, `backward` after a pop or a switch to an earlier tab;
   * undefined before any change and after a replace or a reset (not a way back), which
   * cross-fade.
   */
  readonly direction: TransitionDirection | undefined;
  readonly lastChange: RouteChange | undefined;
  /**
   * The `<RouterView transition>` for the last change: `type` in its direction, mirrored under
   * a right-to-left `textDirection` (read while rendering), `"none"` under reduced motion.
   */
  routerTransition(options?: RouteTransitionOptions): RouterTransition;
  /** Stops following the router. */
  dispose(): void;
}

const adapters = new WeakMap<AnyRouter, RouteTransitions>();

/** A route's screen: shared elements in it hold it while they are. */
interface Screen extends Scope {
  stack: StackRouter<any>;
  key: string;
  users: number;
}

/** The screens shared elements are in, by navigator: their states follow its changes while one is held. */
const followed = new WeakMap<AnyRouter, { screens: Map<string, Screen>; unsubscribe: () => void }>();

/** Shown while its route is its stack's top, in a tab router's shown tab; hidden in another tab (a keep-alive router keeps it). */
function screenState(navigator: AnyRouter, stack: StackRouter<any>, key: string): ScopeState {
  if (navigator.kind === "tabs" && navigator.current.id !== stack.id) return "hidden";
  return stack.route.key === key ? "shown" : "away";
}

/** The scope of the screen rendering: the route the router gives its screen, or the last router's shown route outside any. */
function screenScope(): Scope {
  const navigator = useRouter() as AnyRouter, stack = useStack(), key = useRoute().key;
  const name = `${stack.id}\u0000${key}`;
  let following = followed.get(navigator);
  const existing = following?.screens.get(name);
  if (existing) return existing;
  if (!following) {
    const screens = new Map<string, Screen>();
    following = {
      screens,
      unsubscribe: navigator.subscribe(() => batch(() => {
        for (const [at, screen] of screens) {
          if (screen.users === 0) screens.delete(at);
          else screen.state.value = screenState(navigator, screen.stack, screen.key);
        }
      })),
    };
    followed.set(navigator, following);
  }
  const { screens } = following;
  const screen: Screen = {
    state: signal(screenState(navigator, stack, key)), stack, key, users: 0,
    hold() {
      screen.users++;
      return () => {
        if (--screen.users > 0 || screens.get(name) !== screen) return;
        screens.delete(name);
        if (screens.size > 0 || followed.get(navigator)?.screens !== screens) return;
        followed.get(navigator)!.unsubscribe();
        followed.delete(navigator);
      };
    },
  };
  screens.set(name, screen);
  return screen;
}

/** Follows `router`'s changes (one follower per router) and lets shared elements in its screens know the one shown. */
export function routeTransitions(router: AnyRouter): RouteTransitions {
  const existing = adapters.get(router);
  if (existing) return existing;
  setOuterScope(screenScope);
  let direction: TransitionDirection | undefined;
  let lastChange: RouteChange | undefined;
  let tab = router.kind === "tabs" ? router.tabs.indexOf(router.active) : -1;
  const unsubscribe = router.subscribe((change: RouteChange) => {
    lastChange = change;
    // A router that tells the way (`RouteChange.direction`) and goes `forward` again after a back.
    const given = (change as { direction?: "forward" | "back" | "none" }).direction;
    const action: string = change.action;
    if (given !== undefined) direction = given === "none" ? undefined : given === "back" ? "backward" : "forward";
    else if (action === "push" || action === "forward") direction = "forward";
    else if (action === "pop") direction = "backward";
    else if (action === "tab" && router.kind === "tabs") {
      const next = router.tabs.indexOf(router.active);
      direction = next >= tab ? "forward" : "backward";
    } else direction = undefined;
    if (router.kind === "tabs") tab = router.tabs.indexOf(router.active);
  });
  const adapter: RouteTransitions = {
    get direction() { return direction; },
    get lastChange() { return lastChange; },
    routerTransition({ type = "slide", axis, transition = DEFAULT_TIMING } = {}) {
      if (type === "none" || !moves(transition) || viewport().reducedMotion) return "none";
      const side = transitionSide(direction ? type : "crossfade", direction ?? "forward", { axis, rtl: renderDirection() === "rtl" });
      return { push: side, pop: side, transition: { all: transition } };
    },
    dispose() {
      unsubscribe();
      adapters.delete(router);
    },
  };
  adapters.set(router, adapter);
  return adapter;
}

export interface TransitionRouterViewProps extends Omit<RouterViewProps, "transition">, RouteTransitionOptions {}

/** A tab router that keeps the screens of its hidden tabs mounted (`keepAlive`), as its `keepsAlive` tells. */
function keepsTabs(router: TabRouter<any>): boolean {
  return (router as { keepsAlive?: boolean }).keepsAlive === true;
}

/**
 * A `<RouterView>` whose pushes, pops and replaces move by `type` (default `"slide"`) in their
 * direction, and for a tab router its tab switches too: the tab going away stays until it is out.
 * A tab router keeping its hidden tabs mounted switches at once: its own view keeps the tab going
 * away, hidden, which a second copy would mount twice.
 */
export function TransitionRouterView({ type = "slide", axis, transition = DEFAULT_TIMING, ...props }: TransitionRouterViewProps): VNode {
  const { router, id, style, ...rest } = props;
  const transitions = routeTransitions(router);
  const screens = transitions.routerTransition({ type, axis, transition });
  return router.kind !== "tabs" || keepsTabs(router) ? jsx(RouterView, { ...props, transition: screens }) : jsx(ContentTransition, {
    value: router.active,
    type: transitions.direction ? type : "crossfade",
    direction: transitions.direction ?? "forward",
    axis,
    transition,
    ...(id ? { id } : {}),
    style: { flex: 1, minWidth: 0, minHeight: 0, ...style },
    children: jsx(TabStackView, { ...rest, router, tab: router.active, transition: screens }),
  });
}

/** One tab's stack: the tab router's view while the tab is shown, its stack's as it goes away (as `<RouterView>` keys each). */
function TabStackView({ router, tab, ...props }: Omit<RouterViewProps, "router" | "id" | "style"> & { router: TabRouter<any>; tab: string }): VNode {
  return jsx(RouterView, tab === router.active ? { ...props, router } : { ...props, router: router.stack(tab), backOnEscape: false });
}
