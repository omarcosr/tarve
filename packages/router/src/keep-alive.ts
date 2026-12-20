/**
 * Keep-alive: screens hidden by a navigation stay mounted (state, scroll, focus history) while
 * they are still reachable through back, forward or another tab, up to `max`, the one shown least
 * recently dropped first. Only routers given `keepAlive` have one; their RouterView renders the
 * kept screens transparent and inert, and skips re-rendering them until they show again.
 *
 * Node ids are global to a window, so a screen component is mounted once at a time: a kept screen
 * that would mount one the shown screen mounts in another frame (another entry of its route) is
 * dropped, and mounts afresh when it shows again.
 */
import { frameId } from "./navigation";
import type { StackRouter } from "./stack";
import type { KeepAliveOptions, Navigator, Route, RouteFilter } from "./types";

export interface Screenful {
  route: Route;
  stack: StackRouter<any>;
}

export type KeepAliveHook = "activated" | "deactivated";

function matcher(filter: RouteFilter | undefined): ((route: Route) => boolean) | undefined {
  if (filter === undefined) return undefined;
  if (typeof filter === "function") return filter;
  const items: readonly (string | RegExp)[] = typeof filter === "string" || filter instanceof RegExp ? [filter] : filter;
  return route => items.some(item => typeof item === "string"
    ? route.name === item || route.name.startsWith(`${item}.`)
    : item.test(route.name));
}

function reachable(screen: Screenful): boolean {
  return screen.stack.stack.includes(screen.route) || screen.stack.forwardStack.includes(screen.route);
}

function frames(screen: Screenful): string[] {
  return screen.route.matches.map((_, level) => frameId(screen.stack.id, screen.route, level));
}

/** `a` and `b` mount one screen component in two frames: the node ids inside it would clash. */
export function collides(a: Screenful, b: Screenful): boolean {
  const left = a.route.matches;
  const right = b.route.matches;
  for (let i = 0; i < left.length; i++) {
    const screen = a.stack.definition(left[i]!.name).screen;
    for (let j = 0; j < right.length; j++) {
      if (b.stack.definition(right[j]!.name).screen === screen && frameId(a.stack.id, a.route, i) !== frameId(b.stack.id, b.route, j)) return true;
    }
  }
  return false;
}

const DEFAULT_MAX = 10;

export class KeepAlive {
  /** Hidden screens kept mounted, the one shown least recently first. */
  readonly kept: Screenful[] = [];
  private readonly include: ((route: Route) => boolean) | undefined;
  private readonly exclude: ((route: Route) => boolean) | undefined;
  private readonly max: number;
  private readonly hooks = new Map<string, { activated: Set<() => void>; deactivated: Set<() => void> }>();

  constructor(options: KeepAliveOptions) {
    this.include = matcher(options.include);
    this.exclude = matcher(options.exclude);
    this.max = options.max ?? DEFAULT_MAX;
    if (!(this.max >= 0) || (Number.isFinite(this.max) && !Number.isInteger(this.max))) {
      throw new RangeError(`keepAlive.max must be a whole number of screens, not ${options.max}`);
    }
  }

  keeps(route: Route): boolean {
    return (this.include?.(route) ?? true) && !(this.exclude?.(route) ?? false);
  }

  /**
   * The screen shown changed from `from` to `to`: `from` is kept if it may show again. Returns
   * the activated/deactivated hooks to run once listeners heard of the change.
   */
  shown(from: Screenful | undefined, to: Screenful): () => void {
    const track = this.hooks.size > 0;
    const before = track && from ? frames(from) : [];
    const renderedBefore = track ? new Set([...before, ...this.kept.flatMap(frames)]) : undefined;
    if (from && from.route !== to.route && this.keeps(from.route) && reachable(from)) {
      this.drop(from.route);
      this.kept.push(from);
    }
    this.drop(to.route);
    for (let index = this.kept.length - 1; index >= 0; index--) {
      if (collides(this.kept[index]!, to)) this.kept.splice(index, 1);
    }
    this.prune();
    if (!track) return noop;
    const after = frames(to);
    const renderedAfter = new Set([...after, ...this.kept.flatMap(frames)]);
    const run: (() => void)[] = [];
    for (const id of before) if (!after.includes(id) && renderedAfter.has(id)) run.push(...this.hooks.get(id)?.deactivated ?? []);
    for (const id of after) if (!before.includes(id) && renderedBefore!.has(id)) run.push(...this.hooks.get(id)?.activated ?? []);
    if (run.length === 0) return noop;
    return () => {
      for (const hook of run) {
        try {
          hook();
        } catch (error) {
          console.error("[tarve router] A keep-alive hook failed:", error);
        }
      }
    };
  }

  /** Drops the screens no navigation can show again, then the oldest beyond `max`. */
  prune(): void {
    for (let index = this.kept.length - 1; index >= 0; index--) {
      if (!reachable(this.kept[index]!)) this.kept.splice(index, 1);
    }
    if (this.kept.length > this.max) this.kept.splice(0, this.kept.length - this.max);
  }

  register(frame: string, kind: KeepAliveHook, hook: () => void): () => void {
    let hooks = this.hooks.get(frame);
    if (!hooks) this.hooks.set(frame, hooks = { activated: new Set(), deactivated: new Set() });
    hooks[kind].add(hook);
    return () => {
      hooks[kind].delete(hook);
      if (hooks.activated.size === 0 && hooks.deactivated.size === 0 && this.hooks.get(frame) === hooks) this.hooks.delete(frame);
    };
  }

  private drop(route: Route): void {
    const index = this.kept.findIndex(screen => screen.route === route);
    if (index >= 0) this.kept.splice(index, 1);
  }
}

function noop(): void {}

// A property rather than a WeakMap: every RouterView render looks it up, a router without one included.
const KEEP_ALIVE = Symbol("tarve.router.keepAlive");

export function setKeepAlive(navigator: Navigator, keep: KeepAlive): void {
  Object.defineProperty(navigator, KEEP_ALIVE, { value: keep });
}

export function keepAliveOf(navigator: Navigator): KeepAlive | undefined {
  return (navigator as { [KEEP_ALIVE]?: KeepAlive })[KEEP_ALIVE];
}
