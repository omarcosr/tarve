import type { MotionTransitions, MotionValues } from "@tarve/core";
import type { AttachOptions, CloseRequestEvent, RouterApp } from "./back";

/** One level of a nested match: a layout, or the route itself (the last level). */
export interface RouteLevel {
  /** The level's route name: `settings`, then `settings.profile` for its child. */
  readonly name: string;
  /** The level's full pattern: `/settings/users/:id`. */
  readonly pattern: string;
  /** The level's concrete pathname, without query: `/settings/users/42`. */
  readonly path: string;
  /** The params of this level's pattern: its own and its parents'. */
  readonly params: Readonly<Record<string, string>>;
}

/** One entry of a stack: a route definition filled with params. */
export interface Route<Name extends string = string, Params = Record<string, string>> {
  /** Unique per stack entry: two pushes of the same path get two keys. */
  readonly key: string;
  readonly name: Name;
  /** The concrete path, with its query: `/users/42?tab=posts`. */
  readonly path: string;
  /** The definition's pattern: `/users/:id`. */
  readonly pattern: string;
  readonly params: Params;
  readonly query: Readonly<Record<string, string>>;
  /** Anything passed with `{ state }`: not part of the path. */
  readonly state?: unknown;
  /** Outermost layout first, this route last: one level for a route that has no parent. */
  readonly matches: readonly RouteLevel[];
}

export interface NavigateOptions {
  /** Replace the top entry instead of pushing one. */
  replace?: boolean;
  state?: unknown;
  query?: Record<string, string>;
}

export type RouteAction = "push" | "replace" | "pop" | "forward" | "reset" | "tab";

/** `forward`: push, forward, a later tab; `back`: pop, an earlier tab; `none`: replace, reset. */
export type NavigationDirection = "forward" | "back" | "none";

export interface RouteChange<R extends Route = Route> {
  readonly action: RouteAction;
  readonly direction: NavigationDirection;
  readonly from: R | undefined;
  readonly to: R;
  /** Entries that left the stack. */
  readonly removed: readonly R[];
  /** `Date.now()` of the change: RouterView animates only recent ones. */
  readonly at: number;
}

/** What `subscribe` listeners get once a navigation committed, before the next render: the hook for transition adapters. */
export type NavigationEvent<R extends Route = Route> = RouteChange<R>;

/** A navigation waiting on (or running) its guards. */
export interface Navigation {
  readonly action: RouteAction;
  readonly direction: NavigationDirection;
  /** The route shown when it started; `undefined` for the router's first route. */
  readonly from: Route | undefined;
  /** The route shown if it commits. */
  readonly to: Route;
  /** Aborted when a newer navigation supersedes this one, or back cancels it. */
  readonly signal: AbortSignal;
}

/**
 * What a guard returns: nothing or `true` lets the navigation go on, `false` cancels it, a path
 * (or `{ to, replace?, state? }`) cancels it and navigates there instead.
 */
export type GuardResult = void | undefined | boolean | string | { to: string; replace?: boolean; state?: unknown };

/** `from` is `undefined` for the router's first route (`initial`). */
export type NavigationGuard = (to: Route, from: Route | undefined, navigation: Navigation) => GuardResult | Promise<GuardResult>;

export type NavigationStatus = "done" | "cancelled" | "redirected" | "failed";

export interface NavigationOutcome {
  readonly status: NavigationStatus;
  readonly action: RouteAction;
  readonly direction: NavigationDirection;
  readonly from: Route | undefined;
  readonly to: Route;
  /** Where a guard sent it (`redirected`). */
  readonly redirect?: string;
  /** What a guard threw (`failed`). */
  readonly error?: unknown;
}

/** Route names: exactly, or a layout and every route under it (`"settings"` covers `"settings.profile"`). */
export type RouteFilter = string | RegExp | readonly (string | RegExp)[] | ((route: Route) => boolean);

export interface KeepAliveOptions {
  /** Screens kept mounted while hidden. Default: every route. */
  include?: RouteFilter;
  exclude?: RouteFilter;
  /** Most hidden screens kept; the one shown least recently is dropped first. Default 10. */
  max?: number;
}

/** What `<RouterView>`, `<Link>` and `useRouter()` share between stack and tab routers. */
export interface Navigator {
  readonly kind: "stack" | "tabs";
  readonly id: string;
  /** The route shown; `undefined` only while the first route waits on an async guard. */
  readonly route: Route;
  canGoBack(): boolean;
  /**
   * Goes back one step; `false` when there is nowhere to go. `true` once it started, even if a
   * guard then cancels it. At the root it cancels a navigation waiting on a guard.
   */
  back(): boolean;
  canGoForward(): boolean;
  /** Goes forward to the entry the last back left; `false` when there is none. */
  forward(): boolean;
  /** `go(-n)` goes back n entries, `go(n)` forward n. */
  go(delta: number): boolean;
  /** Pushes (or replaces) the route matching `to`; `undefined` when no route matches. */
  navigate(to: string, options?: NavigateOptions): Route | undefined;
  /** A guard for every navigation, run after the `beforeLeave` guards and before the `beforeEnter` ones; returns its removal. */
  beforeEach(guard: NavigationGuard): () => void;
  /** The navigation waiting on a guard. */
  readonly pending: Navigation | undefined;
  /** Resolves once no navigation is pending, with the outcome of the last one. */
  settled(): Promise<NavigationOutcome | undefined>;
  subscribe(listener: (change: RouteChange) => void): () => void;
  /** Back keys (Alt+Left; Cmd+[ on macOS) and the mouse back button on `app`; also renders `app` after navigations outside handlers. */
  attach(app: RouterApp, options?: AttachOptions): () => void;
  /** `<Window onCloseRequest={router.onCloseRequest}>`: Android's back key pops instead of closing. */
  readonly onCloseRequest: (event: CloseRequestEvent) => void;
  /** Asks the attached app (or the active one) to render. */
  invalidate(): void;
}

export interface TransitionSide {
  enter: MotionValues;
  exit: MotionValues;
}

/** Enter/exit motion of screens, run by the native motion engine (`motionFrom` + `AnimatePresence`). */
export type RouterTransition =
  | "none"
  | "fade"
  | "slide"
  | {
    /** Values a pushed screen starts from and the covered screen leaves to. */
    push: TransitionSide;
    /** Same for `pop`; default: `push` mirrored on `left`/`right`. */
    pop?: TransitionSide;
    /** Default `{ all: { duration: 220, easing: "easeOut" } }`. */
    transition?: MotionTransitions;
  };

export interface ResolvedTransition {
  push: TransitionSide;
  pop: TransitionSide;
  transition: MotionTransitions;
  /** Longest duration + delay, ms. */
  span: number;
}

const DEFAULT_MOTION: MotionTransitions = { all: { duration: 220, easing: "easeOut" } };
const SLIDE = 48;

function mirror(values: MotionValues): MotionValues {
  const out: MotionValues = { ...values };
  if (values.left !== undefined) out.left = -values.left;
  if (values.right !== undefined) out.right = -values.right;
  return out;
}

export function resolveTransition(transition: RouterTransition | undefined): ResolvedTransition | undefined {
  if (!transition || transition === "none") return undefined;
  let push: TransitionSide;
  let pop: TransitionSide | undefined;
  let motion = DEFAULT_MOTION;
  if (transition === "fade") {
    push = { enter: { opacity: 0 }, exit: { opacity: 0 } };
  } else if (transition === "slide") {
    push = { enter: { left: SLIDE, right: -SLIDE, opacity: 0 }, exit: { left: -SLIDE, right: SLIDE, opacity: 0 } };
  } else {
    push = transition.push;
    pop = transition.pop;
    motion = transition.transition ?? DEFAULT_MOTION;
  }
  pop ??= { enter: mirror(push.enter), exit: mirror(push.exit) };
  const span = Math.max(0, ...Object.values(motion).map(entry => (entry?.duration ?? 200) + (entry?.delay ?? 0)));
  return { push, pop, transition: motion, span };
}
