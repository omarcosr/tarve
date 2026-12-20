/**
 * Component instances: `component(setup)` runs `setup` once per instance (its signals, computeds,
 * effects and lifecycle callbacks) and its returned render on every render, and `ErrorBoundary`
 * shows a fallback for the subtree that threw. An instance is identified as a node is: by its
 * place in the tree (keyed items by key) and its component. It mounts after the render that
 * first shows it is on screen, and is removed after the render that no longer shows it, or
 * shows another component in its place, and when its app or window closes.
 */
import { jsx, type Child, type VNode } from "./jsx-runtime";
import { MEMO, type MemoInfo } from "./memo";
import { getOwner, handleError, Owner, runWithOwner } from "./signal";
import { attachRef, detachRef, type RefProp } from "./refs";
import { invalidateOwnerMemos } from "./reconciler/memo-entries";
import { currentRenderScope } from "./render-scope";

/** What the reconciler compiles around a component's subtree (`MemoInfo.owner`). */
export interface OwnerInfo {
  /** `component`'s setup. */
  setup?: (props: any) => (props: any) => Child;
  /** `ErrorBoundary`. */
  boundary?: true;
}

const NEW = 0, MOUNTED = 1, REMOVING = 2, DISPOSED = 3;

/** What the app does for the instances of its render scope. */
export interface LifecycleHost {
  /** Renders again (an ErrorBoundary caught an error, or was reset). */
  update(): void;
  /** An error no ErrorBoundary caught. */
  report(error: unknown, event: string): void;
}

/** One component instance (a `component` or an `ErrorBoundary`) in one render scope. */
export class ComponentOwner extends Owner {
  state = NEW;
  mounts: (() => unknown)[] | undefined;
  /** `component`'s render, what its setup returned. */
  render: ((props: any) => Child) | undefined;
  /** Its place in the last compile that held it: its number in tree order, and the last number inside it. */
  start = 0;
  end = 0;
  /** The commit that last found it rendered. */
  live = 0;
  /** ErrorBoundary: the error it shows. */
  failure: { error: unknown } | undefined;
  /** ErrorBoundary: the failure its last compile rendered the fallback for. */
  fallbackOf: { error: unknown } | undefined;
  /** ErrorBoundary: a commit put its fallback on screen for `failure` (its failed children are gone). */
  showsFallback = false;
  /** `rerender` asked it to render again: no memoized subtree holding it is reused until it does. */
  stale = false;
  props: Record<string, any>;
  readonly reset: () => void;

  constructor(readonly registry: OwnerRegistry, readonly type: Function, readonly info: OwnerInfo, readonly key: string, readonly path: string,
    readonly depth: number, parent: Owner, props: Record<string, any>) {
    super(parent);
    this.props = props;
    this.reset = () => {
      if (this.failure === undefined || this.state >= REMOVING) return;
      this.failure = undefined;
      this.showsFallback = false;
      invalidateOwnerMemos(registry.scope, this);
      registry.host?.update();
    };
  }

  override catch(error: unknown): boolean {
    if (this.info.boundary !== true || this.state !== MOUNTED) return false;
    // Until its fallback replaces them, its failing children's errors are its own: one is shown,
    // the next ones go nowhere. Once the fallback shows, an error is the fallback's: it goes up.
    if (this.failure !== undefined) return !this.showsFallback;
    this.failure = { error };
    invalidateOwnerMemos(this.registry.scope, this);
    tellCaught(this, error);
    this.registry.host?.update();
    return true;
  }
}

/** The owner above an app's top instances: what no ErrorBoundary catches goes to the app. */
class RootOwner extends Owner {
  constructor(readonly registry: OwnerRegistry) {
    super(undefined);
  }

  override catch(error: unknown): boolean {
    const host = this.registry.host;
    if (host === undefined) return false;
    host.report(error, "lifecycle");
    return true;
  }
}

/** The instances of one render scope. */
export interface OwnerRegistry {
  /** By key: the path, and how many instances sit above it at the same path (a component rendering another as its root). */
  owners: Map<string, ComponentOwner>;
  /** Every instance not yet disposed. */
  live: Set<ComponentOwner>;
  /** The instances the running compile rendered or reused, in tree order. */
  log: ComponentOwner[];
  /** The last number the compile gave an instance (`ComponentOwner.start`). */
  counter: number;
  commits: number;
  /** The instance whose subtree is compiling. */
  current: ComponentOwner | undefined;
  /** A compile began that has not committed or been abandoned yet. */
  compiling: boolean;
  /** How many live instances are `stale`. */
  stale: number;
  /** The `stale` instances a compile since the last commit rendered: an abandoned render leaves them `stale` again. */
  refreshed: ComponentOwner[];
  /** Errors boundaries caught while rendering, told to their `onError` once the render commits. */
  caught: [ComponentOwner, unknown][];
  root: RootOwner;
  host: LifecycleHost | undefined;
  /** The render scope they live in (its memo store holds subtrees with them). */
  scope: object;
}

const registries = new WeakMap<object, OwnerRegistry>();

/** The instances of `scope`, cleared for a compile that starts; undefined while it has none. */
export function beginOwners(scope: object): OwnerRegistry | undefined {
  const registry = registries.get(scope);
  if (registry === undefined) return undefined;
  registry.log.length = 0;
  registry.counter = 0;
  registry.caught.length = 0;
  registry.current = undefined;
  registry.compiling = true;
  return registry;
}

/** The instances of `scope`, made by the compile that renders its first one. */
export function ownersOf(scope: object): OwnerRegistry {
  let registry = registries.get(scope);
  if (registry === undefined) {
    const made: OwnerRegistry = { owners: new Map(), live: new Set(), log: [], counter: 0, commits: 0, current: undefined, compiling: true, stale: 0, refreshed: [], caught: [], root: undefined!, host: undefined, scope };
    made.root = new RootOwner(made);
    registries.set(scope, registry = made);
  }
  return registry;
}

/**
 * The instance of `type` at `path` as the compile reaches it: the one it had, or a new one in
 * place of none or of another component's (whose setup runs now). It is the current instance
 * until `exitOwner`.
 */
export function enterOwner(registry: OwnerRegistry, type: Function, info: OwnerInfo, path: string, props: Record<string, any>): ComponentOwner {
  const above = registry.current;
  const parent = above ?? registry.root;
  const depth = above !== undefined && above.path === path ? above.depth + 1 : 0;
  const key = depth === 0 ? path : path + "\u0001" + depth;
  let owner = registry.owners.get(key);
  let created = false;
  if (owner === undefined || owner.type !== type || owner.state >= REMOVING) {
    owner = new ComponentOwner(registry, type, info, key, path, depth, parent, props);
    registry.owners.set(key, owner);
    registry.live.add(owner);
    created = true;
  } else {
    owner.parent = parent;
    owner.props = props;
  }
  owner.start = owner.end = ++registry.counter;
  registry.log.push(owner);
  registry.current = owner;
  if (created && info.setup !== undefined) {
    const setup = info.setup;
    const made = owner;
    try {
      const render = runWithOwner(made, () => setup(props));
      if (typeof render !== "function") throw new TypeError("A component's setup must return its render function");
      made.render = render;
    } catch (error) {
      registry.current = above;
      throw error;
    }
  }
  // It renders now, as it is.
  if (owner.stale) {
    fresh(owner);
    registry.refreshed.push(owner);
  }
  return owner;
}

/** Its subtree compiled: the compile is back in the instance around it. */
export function exitOwner(registry: OwnerRegistry, owner: ComponentOwner): void {
  owner.end = registry.counter;
  registry.current = owner.parent === registry.root ? undefined : owner.parent as ComponentOwner;
}

/** Where an ErrorBoundary's children start: what `rollbackOwners` returns to when they throw. */
export function markOwners(registry: OwnerRegistry): [number, number, number] {
  return [registry.log.length, registry.counter, registry.caught.length];
}

/**
 * Forgets the instances a failed subtree rendered: the ones it made are disposed now (their
 * errors are the failure's, the boundary's to absorb), the ones it had before are removed when
 * the render commits (or stay if it fails).
 */
export function rollbackOwners(registry: OwnerRegistry, mark: [number, number, number]): void {
  const log = registry.log;
  let made: ComponentOwner[] | undefined;
  for (let index = mark[0]; index < log.length; index++) if (log[index]!.state === NEW) (made ??= []).push(log[index]!);
  log.length = mark[0];
  registry.counter = mark[1];
  registry.caught.length = mark[2];
  if (made !== undefined) dispose(registry, made, true);
}

/** A render boundary caught `error` in `owner`'s children: its `onError` hears it once the render commits. */
export function caughtWhileRendering(registry: OwnerRegistry, owner: ComponentOwner, error: unknown): void {
  owner.failure = { error };
  registry.caught.push([owner, error]);
}

/** The instances a memoized subtree compiled since `mark` (`registry.log.length` before it). */
export function ownersSince(registry: OwnerRegistry | undefined, mark: number): ComponentOwner[] | undefined {
  return registry !== undefined && registry.log.length > mark ? registry.log.slice(mark) : undefined;
}

/** What a memo entry compiled under: the instance its top instances hang from. */
export function currentOwnerOf(registry: OwnerRegistry): Owner {
  return registry.current ?? registry.root;
}

/**
 * A memoized subtree reused without compiling: its instances are rendered again where it is,
 * hung from the instance around it now (`under` was the one around it before), which it returns.
 */
export function reuseOwners(registry: OwnerRegistry, owners: ComponentOwner[], under: Owner): Owner {
  const parent = registry.current ?? registry.root;
  const delta = registry.counter + 1 - owners[0]!.start;
  for (let index = 0; index < owners.length; index++) {
    const owner = owners[index]!;
    if (owner.parent === under) owner.parent = parent;
    owner.start += delta;
    owner.end += delta;
    registry.log.push(owner);
  }
  registry.counter += owners.length;
  return parent;
}

/**
 * Whether a memoized subtree may be reused as it is: its instances are all still alive (a retired
 * entry's may have been removed) and none asked to render again (`rerender`).
 */
export function ownersAlive(owners: ComponentOwner[]): boolean {
  const stale = owners[0]!.registry.stale > 0;
  for (let index = 0; index < owners.length; index++) {
    const owner = owners[index]!;
    if (owner.state >= REMOVING || (stale && owner.stale)) return false;
  }
  return true;
}

/** It renders, or is removed: it is no longer `stale`. */
function fresh(owner: ComponentOwner): void {
  owner.stale = false;
  owner.registry.stale--;
}

/** Children before their parent, siblings in tree order. */
const postOrder = (a: ComponentOwner, b: ComponentOwner) => a.end - b.end || b.start - a.start;

function tellCaught(owner: ComponentOwner, error: unknown): void {
  const onError = owner.props.onError as ((error: unknown) => void) | undefined;
  if (typeof onError !== "function") return;
  try {
    onError(error);
  } catch (failure) {
    passUp(owner.parent, failure);
  }
}

/** An error of what `owner` rendered thrown by the app (a ref callback): to the nearest boundary around it, else to `report`. */
export function ownerFailed(owner: Owner | undefined, error: unknown, report: (error: unknown) => void): void {
  for (let at = owner; at !== undefined && !(at instanceof RootOwner); at = at.parent) if (at.catch(error)) return;
  report(error);
}

/** `error` to the nearest live boundary from `owner` up, else to the app; thrown when nothing takes it. */
function passUp(owner: Owner | undefined, error: unknown): void {
  handleError(owner, error);
}

/** Disposes `owners`, children before their parents: each one's cleanups run, last registered first (what they throw is dropped when `absorbed`). */
function dispose(registry: OwnerRegistry, owners: ComponentOwner[], absorbed = false): void {
  for (const owner of owners) owner.state = REMOVING;
  owners.sort(postOrder);
  let unhandled: unknown;
  let failed = false;
  const fail = (owner: ComponentOwner) => (error: unknown) => {
    if (absorbed) return;
    try {
      passUp(owner.parent, error);
    } catch (passed) {
      if (!failed) { failed = true; unhandled = passed; }
    }
  };
  for (const owner of owners) {
    registry.live.delete(owner);
    if (owner.stale) fresh(owner);
    if (registry.owners.get(owner.key) === owner) registry.owners.delete(owner.key);
    owner.mounts = undefined;
    owner.render = undefined;
    owner.runCleanups(fail(owner));
    owner.state = DISPOSED;
  }
  if (failed) throw unhandled;
}

/**
 * The render of `scope` is on screen: the instances it no longer holds are removed (children
 * first), `between` runs (the app attaches its new refs), the errors its boundaries caught reach
 * their `onError`, and the new instances mount (children first, siblings in order).
 */
export function commitOwners(scope: object, host: LifecycleHost, between?: () => void): void {
  const registry = registries.get(scope);
  if (registry === undefined) { between?.(); return; }
  registry.host = host;
  registry.compiling = false;
  registry.refreshed.length = 0;
  const commit = ++registry.commits;
  let created: ComponentOwner[] | undefined;
  let failing: ComponentOwner[] | undefined;
  const log = registry.log;
  for (let index = 0; index < log.length; index++) {
    const owner = log[index]!;
    owner.live = commit;
    if (owner.state === NEW) {
      owner.state = MOUNTED;
      (created ??= []).push(owner);
    }
    if (owner.failure !== undefined && owner.fallbackOf === owner.failure) (failing ??= []).push(owner);
  }
  let removed: ComponentOwner[] | undefined;
  for (const owner of registry.live) if (owner.live !== commit) (removed ??= []).push(owner);
  try {
    if (removed) dispose(registry, removed);
  } finally {
    if (failing) for (const owner of failing) owner.showsFallback = true;
    between?.();
    const caught = registry.caught;
    registry.caught = [];
    for (const [owner, error] of caught) tellCaught(owner, error);
    if (created) {
      created.sort(postOrder);
      for (const owner of created) mount(owner);
    }
    // Asked to render again after this render rendered them.
    if (registry.stale > 0) host.update();
  }
}

/** A boundary around it caught an error its fallback does not show yet: its subtree is going, it does not mount. */
function failingAbove(owner: ComponentOwner): boolean {
  for (let at: Owner | undefined = owner.parent; at instanceof ComponentOwner; at = at.parent) {
    if (at.failure !== undefined && !at.showsFallback) return true;
  }
  return false;
}

function mount(owner: ComponentOwner): void {
  const mounts = owner.mounts;
  if (mounts === undefined) return;
  owner.mounts = undefined;
  for (const callback of mounts) {
    if (owner.state !== MOUNTED || failingAbove(owner)) return;
    try {
      const cleanup = runWithOwner(owner, callback);
      if (typeof cleanup === "function") owner.addCleanup(cleanup as () => void);
    } catch (error) {
      passUp(owner, error);
    }
  }
}

/** A render of `scope` failed: the instances it made go (their setups' cleanups run); the others stay as they were. */
export function abandonOwners(scope: object): void {
  const registry = registries.get(scope);
  if (registry === undefined) return;
  let made: ComponentOwner[] | undefined;
  for (const owner of registry.live) if (owner.state === NEW) (made ??= []).push(owner);
  // What a boundary caught in it never showed: the next render tries its children again.
  for (const [owner] of registry.caught) {
    owner.failure = undefined;
    invalidateOwnerMemos(scope, owner);
  }
  // What it rendered for `rerender` never showed: the next render renders them again.
  for (const owner of registry.refreshed) {
    if (owner.state !== MOUNTED || owner.stale) continue;
    owner.stale = true;
    registry.stale++;
  }
  registry.refreshed.length = 0;
  registry.log.length = 0;
  registry.caught.length = 0;
  registry.current = undefined;
  if (made === undefined) {
    registry.compiling = false;
    return;
  }
  try {
    // While it is `compiling`, what their cleanups ask `rerender` for waits for the next render:
    // they undo the failed render, which asking for one now would render, and fail, again.
    dispose(registry, made);
  } finally {
    registry.compiling = false;
    // An instance the failed render replaced is the one at its place again.
    for (const owner of registry.live) if (!registry.owners.has(owner.key)) registry.owners.set(owner.key, owner);
  }
}

/** The app or window closed (or remounted): every instance of `scope` is removed, children first. */
export function disposeOwners(scope: object): void {
  const registry = registries.get(scope);
  if (registry === undefined) return;
  registries.delete(scope);
  registry.log.length = 0;
  if (registry.live.size === 0) return;
  dispose(registry, [...registry.live]);
}

/**
 * Registers `callback` to run once the instance setting up is on screen: after the render that
 * first shows it commits, once its children mounted. A function it returns runs when the
 * instance is removed.
 */
export function onMount(callback: () => void | (() => void)): void {
  const owner = getOwner();
  if (!(owner instanceof ComponentOwner) || owner.state !== NEW || owner.info.setup === undefined) {
    throw new Error("onMount must be called while a component sets up");
  }
  (owner.mounts ??= []).push(callback);
}

/**
 * A component with an instance: `setup` runs once, when the instance is created, with its first
 * props: there it makes its signals, computeds and effects, and registers `onMount` and
 * `onCleanup`. The function it returns renders the instance, with the current props, on every
 * render. Effects and cleanups it registers end when the instance is removed.
 */
export function component<P extends object = Record<string, never>>(setup: (props: P) => (props: P) => Child): (props: P) => VNode {
  const owned = (props: P): VNode => jsx(owned, props as Record<string, any>);
  const info: MemoInfo<P> = { render: owned, equal: () => false, owner: { setup: setup as OwnerInfo["setup"] } };
  (owned as unknown as Record<symbol, MemoInfo<P>>)[MEMO] = info;
  Object.defineProperty(owned, "name", { value: setup.name || "Component" });
  return owned;
}

/**
 * Called while a component sets up: a function that renders the instance again in the app's next
 * render, a `memo` or template subtree holding it included (it compiles again; the other memoized
 * subtrees stay as they are). For a render that reads what its props do not carry: an effect
 * calls it when that changes. Calls before the next render render once; after the instance is
 * removed, a call does nothing. A render that fails (a throw no boundary catches) leaves the call
 * for the render after it, as do the calls undoing it makes (they start no render).
 */
export function rerender(): () => void {
  const owner = getOwner();
  if (!(owner instanceof ComponentOwner) || owner.state !== NEW || owner.info.setup === undefined) {
    throw new Error("rerender must be called while a component sets up");
  }
  return () => {
    if (owner.state >= REMOVING) return;
    const registry = owner.registry;
    if (!owner.stale) {
      owner.stale = true;
      registry.stale++;
    }
    // A compile in progress renders it if it has not reached it yet; else its commit asks again.
    if (!registry.compiling) registry.host?.update();
  };
}

/**
 * Read while a component renders: the props the nearest instance of `type` (a `component`) around
 * it renders with now, the instance rendering included (as DOM `closest`), or undefined outside
 * any. It hands a value down a subtree (a context): the subtree is the instance's while it renders,
 * so what a throw cuts short, an ErrorBoundary catching it, leaves nothing open. It is a plain
 * read, not a dependency: a `memo` or template subtree reused as it is does not read it again, so
 * it sees neither new props nor an instance put around it or taken away at its place. An instance
 * whose value changes passes a signal (bound by the readers, or followed by an effect calling
 * `rerender`), and one that comes and goes stays rendered, a prop of its own turning it off.
 */
export function closestProps<P extends object>(type: (props: P) => VNode): P | undefined {
  for (let at: Owner | undefined = registries.get(currentRenderScope())?.current; at instanceof ComponentOwner; at = at.parent) {
    if (at.type === type) return at.props as P;
  }
  return undefined;
}

export interface ErrorBoundaryProps {
  /** Shown in place of the children while it holds an error: a node, or one made from the error and a `reset` that renders the children again. */
  fallback: Child | ((error: unknown, reset: () => void) => Child);
  /** Hears each error it catches. */
  onError?: (error: unknown) => void;
  children?: Child;
}

/**
 * Catches an error thrown while its children render (a component, its setup), and by their
 * effects, `onMount` callbacks and ref callbacks after: their subtree is removed (its instances
 * disposed) and `fallback` shows in its place, with instances of its own, the rest of the app
 * keeps running. The errors the failing subtree throws after the first are absorbed (`onError`
 * hears the first), and what of it has not mounted yet never mounts. An error of the fallback
 * goes to the boundary around it. Errors thrown by event handlers are not caught: the tree is
 * unchanged by them, they go to the app's `onError` (as in React).
 */
export function ErrorBoundary(props: ErrorBoundaryProps): VNode {
  return jsx(ErrorBoundary, props as unknown as Record<string, any>);
}
(ErrorBoundary as unknown as Record<symbol, MemoInfo<ErrorBoundaryProps>>)[MEMO] = { render: ErrorBoundary, equal: () => false, owner: { boundary: true } };

/** Hands `handle` to `ref` while the instance setting up is mounted: a component exposing its own handle through its `ref` prop. */
export function expose<T>(ref: RefProp<T> | null | undefined, handle: T): void {
  if (ref == null) return;
  onMount(() => {
    attachRef(ref, handle);
    return () => detachRef(ref, handle);
  });
}
