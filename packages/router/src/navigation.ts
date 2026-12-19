/**
 * Guarded navigations: one controller per router (a tab router's stacks share theirs), so the
 * newest navigation always wins: starting one supersedes the one still waiting on a guard, whose
 * late answer is then ignored. Guards that answer synchronously commit synchronously.
 */
import type { GuardResult, Navigation, NavigationDirection, NavigationGuard, NavigationOutcome, NavigationStatus, Route, RouteAction, RouteChange } from "./types";

export interface NavigationRequest {
  action: RouteAction;
  direction: NavigationDirection;
  /** Nothing before a router's first route. */
  from: Route | undefined;
  to: Route;
  /** In the order they run. */
  guards: readonly NavigationGuard[];
  /** Applies the change: the stack (or the active tab) changes and listeners hear of it. */
  commit(): void;
  /** Navigates to a guard's redirect; `false` when no route matches it. */
  redirect(to: string, replace: boolean, state: unknown): boolean;
  /** Renders after a navigation that waited ended without a change (`pending` is cleared). */
  render(): void;
}

const MAX_REDIRECTS = 16;

class Pending implements Navigation {
  finished = false;
  waited = false;
  private superseded = false;
  /** Made when a guard first reads `signal`: most navigations never need one. */
  private controller: AbortController | undefined;
  constructor(readonly request: NavigationRequest, readonly redirects: number) {}
  get action() { return this.request.action; }
  get direction() { return this.request.direction; }
  get from() { return this.request.from; }
  get to() { return this.request.to; }
  get signal(): AbortSignal {
    if (!this.controller) {
      this.controller = new AbortController();
      if (this.superseded) this.controller.abort();
    }
    return this.controller.signal;
  }
  abort(): void {
    this.superseded = true;
    this.controller?.abort();
  }
}

function thenable(value: unknown): value is PromiseLike<GuardResult> {
  return typeof (value as { then?: unknown } | null | undefined)?.then === "function";
}

export class Navigations {
  pending: Pending | undefined;
  /** How the last navigation ended: its outcome, or the change it committed (an outcome once asked). */
  private ended: NavigationOutcome | RouteChange | undefined;
  private waiters: ((outcome: NavigationOutcome | undefined) => void)[] = [];
  /** Redirects that led to the navigation being started now. */
  private redirects = 0;

  constructor(private readonly onError: ((error: unknown, navigation: Navigation) => void) | undefined) {}

  get last(): NavigationOutcome | undefined {
    const ended = this.ended;
    if (ended === undefined || "status" in ended) return ended;
    return { status: "done", action: ended.action, direction: ended.direction, from: ended.from, to: ended.to };
  }

  /** A navigation committed `change`, guarded or not. */
  done(change: RouteChange): void {
    this.ended = change;
  }

  /** Cancels the navigation waiting on a guard; `false` when none is. */
  cancel(): boolean {
    const navigation = this.pending;
    if (!navigation) return false;
    navigation.abort();
    this.end(navigation, "cancelled");
    return true;
  }

  run(request: NavigationRequest): void {
    const previous = this.pending;
    if (previous) {
      previous.finished = true;
      this.pending = undefined;
      previous.abort();
    }
    const navigation = new Pending(request, this.redirects);
    if (request.guards.length === 0) {
      this.commit(navigation);
      return;
    }
    this.pending = navigation;
    this.step(navigation, 0);
  }

  settled(): Promise<NavigationOutcome | undefined> {
    if (!this.pending) return Promise.resolve(this.last);
    return new Promise(resolve => { this.waiters.push(resolve); });
  }

  private step(navigation: Pending, index: number): void {
    const { guards } = navigation.request;
    while (index < guards.length) {
      let result: GuardResult | PromiseLike<GuardResult>;
      try {
        result = guards[index++]!(navigation.to, navigation.from, navigation);
      } catch (error) {
        if (!navigation.finished) this.fail(navigation, error);
        return;
      }
      if (thenable(result)) {
        navigation.waited = true;
        result.then(
          value => { if (!navigation.finished && this.answer(navigation, value)) this.step(navigation, index); },
          error => { if (!navigation.finished) this.fail(navigation, error); },
        );
        return;
      }
      // A guard that navigated itself superseded this navigation.
      if (navigation.finished || !this.answer(navigation, result)) return;
    }
    this.commit(navigation);
  }

  /** `true` when the navigation goes on. */
  private answer(navigation: Pending, value: GuardResult): boolean {
    if (value === undefined || value === true) return true;
    if (value === false) {
      this.end(navigation, "cancelled");
      return false;
    }
    if (typeof value === "string" || (typeof value === "object" && value !== null && typeof value.to === "string")) {
      this.redirect(navigation, typeof value === "string" ? { to: value } : value);
      return false;
    }
    this.fail(navigation, new TypeError(`A navigation guard returned ${String(value)}: return nothing, a boolean, a path or { to }`));
    return false;
  }

  private outcome(navigation: Pending, status: NavigationStatus, extra: { redirect?: string; error?: unknown } = {}): NavigationOutcome {
    return { status, action: navigation.action, direction: navigation.direction, from: navigation.from, to: navigation.to, ...extra };
  }

  private release(navigation: Pending): void {
    navigation.finished = true;
    if (this.pending === navigation) this.pending = undefined;
  }

  private commit(navigation: Pending): void {
    this.release(navigation);
    navigation.request.commit();
    this.settle();
  }

  private end(navigation: Pending, status: NavigationStatus, extra?: { redirect?: string; error?: unknown }): void {
    this.release(navigation);
    this.ended = this.outcome(navigation, status, extra);
    if (navigation.waited) navigation.request.render();
    this.settle();
  }

  private fail(navigation: Pending, error: unknown): void {
    this.end(navigation, "failed", { error });
    if (this.onError) this.onError(error, navigation);
    else console.error("[tarve router] A navigation guard failed:", error);
  }

  private redirect(navigation: Pending, target: { to: string; replace?: boolean; state?: unknown }): void {
    if (navigation.redirects >= MAX_REDIRECTS) {
      this.fail(navigation, new Error(`Navigation guards redirected more than ${MAX_REDIRECTS} times in a row (last to ${target.to})`));
      return;
    }
    this.release(navigation);
    this.ended = this.outcome(navigation, "redirected", { redirect: target.to });
    this.redirects = navigation.redirects + 1;
    let matched: boolean;
    try {
      // A pop's redirect takes the place of the screen it was leaving.
      const replace = target.replace ?? (navigation.action === "replace" || navigation.action === "pop");
      matched = navigation.request.redirect(target.to, replace, target.state);
    } finally {
      this.redirects = 0;
    }
    if (!matched) {
      this.fail(navigation, new Error(`No route matches the redirect to ${target.to}`));
      return;
    }
    if (navigation.waited && !this.pending) navigation.request.render();
    this.settle();
  }

  private settle(): void {
    if (this.pending || this.waiters.length === 0) return;
    const waiters = this.waiters;
    this.waiters = [];
    for (const resolve of waiters) resolve(this.last);
  }
}

/** Identity of the frame `route` shows at `level`: a layout's is its name and path (routes under it share it), a route's its key. */
export function frameId(stackId: string, route: Route, level: number): string {
  const matches = route.matches;
  return level < matches.length - 1 ? `${stackId}|${matches[level]!.name}|${matches[level]!.path}` : route.key;
}

function list(guard: NavigationGuard | readonly NavigationGuard[] | undefined): readonly NavigationGuard[] {
  return guard === undefined ? [] : typeof guard === "function" ? [guard] : guard;
}

export interface GuardedDefinition {
  beforeEnter?: NavigationGuard | readonly NavigationGuard[];
  beforeLeave?: NavigationGuard | readonly NavigationGuard[];
}

export interface Located {
  route: Route;
  stackId: string;
  /** The definition of a level, by its route name. */
  definition(name: string): GuardedDefinition;
}

/**
 * The guards of a navigation, in their order: `beforeLeave` of the levels it leaves (innermost
 * first), then `global`, then `beforeEnter` of the levels it enters (outermost first). A layout
 * both routes share is neither left nor entered. `from` is missing for a router's first route.
 */
export function navigationGuards(from: Located | undefined, to: Located, global: readonly NavigationGuard[], routeGuards: boolean): NavigationGuard[] {
  if (!routeGuards) return [...global];
  const leaving = from ? from.route.matches.map((_, level) => frameId(from.stackId, from.route, level)) : [];
  const entering = to.route.matches.map((_, level) => frameId(to.stackId, to.route, level));
  const out: NavigationGuard[] = [];
  for (let level = leaving.length - 1; level >= 0; level--) {
    if (!entering.includes(leaving[level]!)) out.push(...list(from!.definition(from!.route.matches[level]!.name).beforeLeave));
  }
  out.push(...global);
  for (let level = 0; level < entering.length; level++) {
    if (!leaving.includes(entering[level]!)) out.push(...list(to.definition(to.route.matches[level]!.name).beforeEnter));
  }
  return out;
}
