const defaultRenderScope = {};
let activeRenderScope: object = defaultRenderScope;
let activeRenderEpoch = 0;
let activeRenderDepth = 0;
const renderEpochs = new WeakMap<object, number>();

export function currentRenderScope(): object {
  return activeRenderScope;
}

export function currentRenderEpoch(): number {
  return activeRenderEpoch;
}

export function withRenderScope<T>(scope: object | undefined, render: () => T): T {
  const target = scope ?? defaultRenderScope;
  const previousScope = activeRenderScope;
  const previousEpoch = activeRenderEpoch;
  const previousDepth = activeRenderDepth;
  const nested = previousDepth > 0 && previousScope === target;
  if (nested) {
    activeRenderDepth = previousDepth + 1;
  } else {
    const nextEpoch = (renderEpochs.get(target) ?? 0) + 1;
    renderEpochs.set(target, nextEpoch);
    activeRenderScope = target;
    activeRenderEpoch = nextEpoch;
    activeRenderDepth = 1;
  }
  try {
    const result = render();
    if (!nested) scopeEndHooks.get(target)?.forEach(hook => hook(activeRenderEpoch));
    return result;
  } finally {
    activeRenderScope = previousScope;
    activeRenderEpoch = previousEpoch;
    activeRenderDepth = previousDepth;
  }
}

const scopeEndHooks = new WeakMap<object, Set<(epoch: number) => void>>();

/**
 * Calls `hook` with the epoch each time a render of `scope` returns, every component of that pass
 * rendered: state of components the pass left out can go then, not at the next pass's first use.
 * A render that throws runs no hook, as it saw only part of the tree.
 */
export function onRenderScopeEnd(scope: object, hook: (epoch: number) => void): void {
  let hooks = scopeEndHooks.get(scope);
  if (!hooks) scopeEndHooks.set(scope, hooks = new Set());
  hooks.add(hook);
}

const scopedStores = new WeakMap<object, Map<symbol, unknown>>();

/**
 * Module state kept per render scope (one app, one remount, one test renderer),
 * like a DOM document keeps its elements' state. Read during render; event
 * handlers close over the value they received at render time.
 */
export function scopedState<T>(key: symbol, create: () => T, scope: object = activeRenderScope): T {
  let store = scopedStores.get(scope);
  if (!store) scopedStores.set(scope, store = new Map());
  let value = store.get(key) as T | undefined;
  if (value === undefined) store.set(key, value = create());
  return value;
}

/**
 * The path of the component the reconciler is calling, set as it calls each (`componentPath`), and
 * the `textDirection` it inherits (`renderDirection`).
 */
export const renderingComponent: { path: string; direction: unknown } = { path: "root", direction: undefined };

/**
 * Read while a component renders: the `textDirection` its nodes inherit (CSS `direction`, HTML
 * `dir`), or `own`, the one its root sets. Built-in controls mirror their icons, placements and
 * arrow keys by it, as a browser does.
 */
export function renderDirection(own?: unknown): "ltr" | "rtl" {
  return (own ?? renderingComponent.direction) === "rtl" ? "rtl" : "ltr";
}

/** What a left-to-right control means by `key`: under right-to-left, ArrowLeft and ArrowRight swap. */
export function logicalArrow(key: string, direction: "ltr" | "rtl"): string {
  if (direction === "ltr") return key;
  return key === "ArrowLeft" ? "ArrowRight" : key === "ArrowRight" ? "ArrowLeft" : key;
}

/**
 * Read while a component renders: its place in the tree, the id its root node takes without one
 * of its own. Unique and the same render after render (React's `useId`), so a component can name
 * the nodes it focuses from a handler without an `id` prop.
 */
export function componentPath(): string {
  return renderingComponent.path;
}

const FOCUS_REQUEST = Symbol("tarve.focusRequest");
const focusRequest = (scope: object) => scopedState(FOCUS_REQUEST, () => ({ id: undefined as string | undefined, render: false }), scope);

/**
 * A component's `app.focus`: the app rendering `scope` focuses `id` after its next commit (a
 * Combobox giving focus back to its trigger as its popup closes). The latest request wins.
 */
export function requestFocus(scope: object, id: string): void {
  focusRequest(scope).id = id;
}

/**
 * A built-in control's handler changed state of its own that its render reads (an uncontrolled
 * Select opening): the app rendering `scope` renders again after the handler, under
 * `renderAfterHandlers: false` too.
 */
export function requestRender(scope: object): void {
  focusRequest(scope).render = true;
}

/** Whether `scope`'s next commit has something to do since its last render: a `requestRender` or a focus request. */
export function renderRequested(scope: object): boolean {
  const request = focusRequest(scope);
  return request.render || request.id !== undefined;
}

/** The pending focus request of `scope`, now taken, with any `requestRender`. */
export function takeFocusRequest(scope: object): string | undefined {
  const request = focusRequest(scope);
  const id = request.id;
  request.id = undefined;
  request.render = false;
  return id;
}

/** Forgets every scoped state of a scope (tests). */
export function resetScopedState(scope: object = activeRenderScope): void {
  scopedStores.delete(scope);
}

