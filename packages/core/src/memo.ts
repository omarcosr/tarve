import type { VNode } from "./jsx-runtime";

/** Marks a component made by {@link memo}; the reconciler reads it. */
export const MEMO = Symbol.for("tarve.memo");

export interface MemoInfo<P> {
  render: (props: P) => VNode;
  equal: (previous: P, next: P) => boolean;
  /** A compiled JSX template (jsx-compile.ts): it renders one element, which keeps its list position. */
  template?: boolean;
  /** Not a memo: a component with an instance (lifecycle.ts), which the reconciler compiles around its subtree. */
  owner?: import("./lifecycle").OwnerInfo;
}

/**
 * Marks a component whose output depends only on its props (a layout box, a text): no state,
 * no context, no module variables. The reconciler then reuses an unchanged list item made of
 * such components without compiling it again (`sameVNode`).
 */
export const PURE = Symbol.for("tarve.pure");

export function markPure<T extends Function>(component: T): T {
  (component as unknown as Record<symbol, boolean>)[PURE] = true;
  return component;
}

/**
 * Whether two VNodes compile the same: equal types and keys, props equal as plain data, and
 * every element in them pure: `pureElement` (the reconciler's call: native kinds and plain
 * HTML boxes; elements such as `<video>` expand with state and are not) or a component marked
 * with {@link markPure}. Anything else, a component that may read state included, is never the same.
 */
export function sameVNode(a: VNode, b: VNode, pureElement: (vnode: VNode) => boolean, at?: CompareContext): boolean {
  const outer = pureCheck, outerContext = context;
  pureCheck = pureElement;
  context = at;
  impure = false;
  try {
    return sameNode(a, b);
  } finally {
    pureCheck = outer;
    context = outerContext;
  }
}

/**
 * A comparison against a memo entry, which makes it stricter and looser in one way each:
 * - An object both VNodes share (a style constant) may have been changed in place since the
 *   entry compiled: it is compared with a copy taken when it was first seen shared, and the
 *   entry is the same only if the copy has not changed since `compiledAt`. (The first time an
 *   object is seen shared, it is not.)
 * - Event handlers (`on…` props) may be new functions: each pair is listed in `old`/`next` for
 *   the caller to swap into the entry's handler table, and does not make the VNodes differ.
 */
export interface CompareContext {
  /** The compile comparing (`nextMemoEpoch`). */
  now: number;
  /** The compile that made the entry. */
  compiledAt: number;
  old: Function[];
  next: Function[];
  /** Set when a shared object was seen for the first time (no evidence that caching fails). */
  firstShared: boolean;
  /** The objects of `b` compared by value with other objects of `a` (see {@link noteSwapped}). */
  swapped: object[];
}
let context: CompareContext | undefined;

const CHECKED = Symbol("checked");
const CHANGED = Symbol("changed");
const HELD = Symbol("held");
/**
 * The copy of a shared object, carrying the compiles that last checked it and last saw it change:
 * no record beside each copy for every collection to walk. A value `copyData` keeps by reference
 * (a class instance) is held in a wrapper, the app's object never written.
 */
interface SharedCopy { [CHECKED]: number; [CHANGED]: number; [HELD]?: unknown }
const sharedCopies = new WeakMap<object, SharedCopy>();

function newCopy(value: object, now: number): SharedCopy {
  const data = copyData(value, 0);
  const copy = (data === value ? { [HELD]: value } : data) as SharedCopy;
  copy[CHECKED] = now;
  copy[CHANGED] = now;
  return copy;
}

function copied(copy: SharedCopy): unknown {
  return HELD in copy ? copy[HELD] : copy;
}

/**
 * Plain data in props nests a few levels (a style's state styles, a shadow): deeper is taken for a
 * cycle, found here rather than by overflowing the stack (milliseconds per item on Bun). The same
 * bound as `qjs_sets.rs`, for the same reason.
 */
const DATA_DEPTH = 64;

/**
 * A copy of plain data: arrays and plain objects copied, anything else (VNodes, functions) by
 * reference. Throws on data nested deeper than `DATA_DEPTH`, as a getter that throws does.
 */
function copyData(value: unknown, depth: number): unknown {
  if (typeof value !== "object" || value === null || isVNodeLike(value)) return value;
  if (depth > DATA_DEPTH) throw new RangeError("Data nested too deep to copy");
  if (Array.isArray(value)) {
    const out: unknown[] = [];
    for (let index = 0; index < value.length; index++) {
      const item = value[index];
      out.push(typeof item === "object" && item !== null ? copyData(item, depth + 1) : item);
    }
    return out;
  }
  const prototype = Object.getPrototypeOf(value);
  if (prototype !== Object.prototype && prototype !== null) return value;
  const out: Record<string, unknown> = {};
  const keys = Object.keys(value);
  for (let index = 0; index < keys.length; index++) {
    const key = keys[index]!, field = (value as Record<string, unknown>)[key];
    // Inline: most fields are strings and numbers, and a call per leaf is the cost.
    out[key] = typeof field === "object" && field !== null ? copyData(field, depth + 1) : field;
  }
  return out;
}

/** Whether `value` still holds what `copyData` copied into `copy`. */
function sameAsCopy(value: unknown, copy: unknown): boolean {
  if (typeof value !== "object" || value === null || isVNodeLike(value)) return Object.is(value, copy);
  if (Array.isArray(value)) {
    if (!Array.isArray(copy) || copy.length !== value.length) return false;
    for (let index = 0; index < value.length; index++) if (!sameAsCopy(value[index], copy[index])) return false;
    return true;
  }
  const prototype = Object.getPrototypeOf(value);
  if (prototype !== Object.prototype && prototype !== null) return value === copy;
  if (typeof copy !== "object" || copy === null || copy === value) return false;
  const keys = Object.keys(value);
  if (keys.length !== Object.keys(copy).length) return false;
  for (let index = 0; index < keys.length; index++) {
    const key = keys[index]!;
    if (!hasOwn.call(copy, key)) return false;
    const field = (value as Record<string, unknown>)[key], kept = (copy as Record<string, unknown>)[key];
    if (typeof field === "object" && field !== null ? !sameAsCopy(field, kept) : !Object.is(field, kept)) return false;
  }
  return true;
}

/** An object both sides share has not changed in place since the entry compiled (see `CompareContext`). */
function sharedUnchanged(value: object, at: CompareContext): boolean {
  const known = sharedCopies.get(value);
  if (known === undefined) {
    sharedCopies.set(value, newCopy(value, at.now));
    at.firstShared = true;
    return false;
  }
  return checkShared(value, known, at.now)[CHANGED] <= at.compiledAt;
}

/**
 * After a reuse that took objects equal by value in place of the entry's (`swapped`): those
 * already known shared get their copies checked now, so a later change of one (or a return to an
 * older copy's value) shows, though the entry was compiled with the other object.
 */
export function noteSwapped(at: CompareContext): void {
  const swapped = at.swapped;
  for (let index = 0; index < swapped.length; index++) {
    const value = swapped[index]!;
    const known = sharedCopies.get(value);
    if (known !== undefined) checkShared(value, known, at.now);
  }
}

/** Compares a shared object with its copy once per compile; a change takes a new copy, marked `now`. The copy now. */
function checkShared(value: object, known: SharedCopy, now: number): SharedCopy {
  if (known[CHECKED] === now) return known;
  // Marked once compared: an object whose comparison threw is never taken for unchanged.
  if (sameAsCopy(value, copied(known))) {
    known[CHECKED] = now;
    return known;
  }
  const fresh = newCopy(value, now);
  sharedCopies.set(value, fresh);
  return fresh;
}

/**
 * Brings the copies of the data objects in a just compiled entry's item up to compile `now`,
 * taking one for each object not yet copied: a later comparison reads the entry's objects as
 * they were when it compiled, not as changed in place since (or as an older copy held them).
 */
export function noteSharedAt(value: unknown, now: number, pureElement: (vnode: VNode) => boolean): void {
  if (typeof value !== "object" || value === null) return;
  const props = (value as { props?: unknown }).props;
  // Inline `isVNodeLike`: a call per object walked is the cost on QuickJS.
  if (props !== undefined ? "type" in value && "key" in value : "props" in value && "type" in value && "key" in value) {
    const vnode = value as VNode, fields = props as Record<string, unknown>;
    const keys = Object.keys(fields);
    let pure = false;
    for (let index = 0; index < keys.length; index++) {
      const prop = fields[keys[index]!];
      // Inline: most props are strings and numbers, and a call per leaf is the cost.
      if (typeof prop !== "object" || prop === null) continue;
      // `sameNode` stops at a VNode that is not pure, so nothing under it is ever compared: its
      // props are an app component's own objects, whose getters copying would run. Asked at
      // the first object prop (inline `pureRoot`), so a VNode of strings and numbers never pays.
      if (!pure) {
        const type = vnode.type;
        if (typeof type === "function" ? (type as unknown as Record<symbol, unknown>)[PURE] !== true : typeof type !== "string" || !pureElement(vnode)) return;
        pure = true;
      }
      noteSharedAt(prop, now, pureElement);
    }
    return;
  }
  if (Array.isArray(value)) {
    noteCopy(value, now);
    for (let index = 0; index < value.length; index++) noteSharedAt(value[index], now, pureElement);
    return;
  }
  const prototype = Object.getPrototypeOf(value);
  if (prototype !== Object.prototype && prototype !== null) return;
  noteCopy(value, now);
  const keys = Object.keys(value);
  for (let index = 0; index < keys.length; index++) {
    const field = (value as Record<string, unknown>)[keys[index]!];
    if (typeof field === "object" && field !== null) noteSharedAt(field, now, pureElement);
  }
}

function noteCopy(value: object, now: number): void {
  const known = sharedCopies.get(value);
  if (known !== undefined) checkShared(value, known, now);
  else sharedCopies.set(value, newCopy(value, now));
}

/** An entry's object compared with a different one: it must still hold what it held when the entry compiled. */
function oldUnchanged(x: object, at: CompareContext): boolean {
  const known = sharedCopies.get(x);
  if (known === undefined) return true;
  return checkShared(x, known, at.now)[CHANGED] <= at.compiledAt;
}

/** `on` and a capital: an event handler prop. */
function handlerKey(key: string): boolean {
  if (key.charCodeAt(0) !== 111 /* o */ || key.charCodeAt(1) !== 110 /* n */) return false;
  const third = key.charCodeAt(2);
  return third >= 65 && third <= 90;
}

/** One prop of two VNodes (or data objects) at `key`: equal data, or two handlers to swap. */
function sameProp(key: string, a: unknown, b: unknown, q: Record<string, unknown>): boolean {
  if (a === b && a !== undefined && typeof a !== "object") return true;
  if (!hasOwn.call(q, key)) return false;
  if (context !== undefined && typeof a === "function" && typeof b === "function" && handlerKey(key)) {
    context.old.push(a);
    context.next.push(b);
    return true;
  }
  return sameData(a, b);
}

// Module-level helpers rather than closures made per call: an interpreter (QuickJS on Android)
// pays for every closure and `for…in`, and a list compares thousands of items per render.
let pureCheck: (vnode: VNode) => boolean = () => false;
const hasOwn = Object.prototype.hasOwnProperty;
/** The last comparison met an element that is not pure (see {@link comparedImpure}). */
let impure = false;

function isPure(node: VNode): boolean {
  const type = node.type;
  const pure = typeof type === "string"
    ? pureCheck(node)
    : typeof type === "function" && (type as unknown as Record<symbol, unknown>)[PURE] === true;
  if (!pure) impure = true;
  return pure;
}

/**
 * Whether the last {@link sameVNode} or {@link sameVNodeExceptText} that returned false met an
 * element that is not pure: such a VNode is never the same as any other, so caching it only costs.
 */
export function comparedImpure(): boolean {
  return impure;
}

function isVNodeLike(value: object): value is VNode {
  // `props` first: a style or data object lacks it, so one lookup settles most calls.
  return (value as { props?: unknown }).props !== undefined ? "type" in value && "key" in value : "props" in value && "type" in value && "key" in value;
}

function everyVNode(child: unknown): boolean {
  if (typeof child !== "object" || child === null) return true;
  if (Array.isArray(child)) {
    for (let index = 0; index < child.length; index++) if (!everyVNode(child[index])) return false;
    return true;
  }
  if (isVNodeLike(child)) {
    if (!isPure(child)) return false;
    const props = child.props as Record<string, unknown>;
    for (const key in props) if (!everyVNode(props[key])) return false;
  }
  return true;
}

/** Plain data equal by value: what a pure subtree's output can depend on. Functions only by identity. */
function sameData(x: unknown, y: unknown): boolean {
  // The same object: equal (unless changed in place since the entry compiled), but a VNode in it must still be pure.
  if (Object.is(x, y)) {
    if (typeof x !== "object" || x === null) return true;
    if (context !== undefined && !isVNodeLike(x) && !sharedUnchanged(x, context)) return false;
    return (slotList === undefined || slotsIn(x)) && everyVNode(x);
  }
  if (typeof x !== "object" || typeof y !== "object" || x === null || y === null) return false;
  if (Array.isArray(x)) {
    if (!Array.isArray(y) || x.length !== y.length) return false;
    if (context !== undefined) {
      if (!oldUnchanged(x, context)) return false;
      context.swapped.push(y);
    }
    for (let index = 0; index < x.length; index++) {
      const a = x[index], b = y[index];
      // Inline: most leaves are equal strings and numbers, and a call per leaf is the cost.
      if ((a !== b || typeof a === "object") && !sameData(a, b)) return false;
    }
    return true;
  }
  if (Array.isArray(y)) return false;
  // A VNode-like `y` beside plain `x` fails below: equal key sets would make `x` VNode-like too.
  if (isVNodeLike(x)) return isVNodeLike(y) && sameNode(x, y);
  if (context !== undefined) {
    if (!oldUnchanged(x, context)) return false;
    context.swapped.push(y);
  }
  return sameFields(x, y);
}

/** Two distinct plain objects equal key by key. */
function sameFields(x: object, y: object): boolean {
  const prototype = Object.getPrototypeOf(x);
  if ((prototype !== Object.prototype && prototype !== null) || Object.getPrototypeOf(y) !== prototype) return false;
  const p = x as Record<string, unknown>, q = y as Record<string, unknown>;
  const keys = Object.keys(p);
  if (keys.length !== Object.keys(q).length) return false;
  for (let index = 0; index < keys.length; index++) {
    const key = keys[index]!;
    const a = p[key], b = q[key];
    // Inline: most props are equal strings and numbers.
    if (a === b && a !== undefined && typeof a !== "object") continue;
    if (!sameProp(key, a, b, q)) return false;
  }
  return true;
}

function sameNode(x: VNode, y: VNode): boolean {
  if (x === y) {
    if (slotList !== undefined && !sameSlots(x)) return false;
    return everyVNode(x);
  }
  if (x.type !== y.type || x.key !== y.key || !isPure(x)) return false;
  if (slotList !== undefined) {
    const index = slotOf(x);
    if (index >= 0) return sameSlot(x, y, index);
  }
  // Props objects are a VNode's own, never shared data: not listed in `swapped`.
  return x.props === y.props ? sameData(x.props, y.props) : sameFields(x.props as object, y.props as object);
}

/**
 * Marks a component whose `children` reach its native text node unchanged and nothing else:
 * new primitive children only change that node's text (the reconciler patches it in place).
 */
export const TEXT_SLOT = Symbol.for("tarve.textSlot");

export function markTextSlot<T extends Function>(component: T): T {
  (component as unknown as Record<symbol, boolean>)[TEXT_SLOT] = true;
  return component;
}

// sameVNodeExceptText's state: module-level, like pureCheck, so the recursion stays closure-free.
let slotList: readonly VNode[] | undefined;
/** slotList by VNode when it is long; short lists are searched (an item has a text or two). */
let slotMap: Map<VNode, number> | undefined;
function slotOf(node: VNode): number {
  if (slotMap !== undefined) return slotMap.get(node) ?? -1;
  return slotList!.indexOf(node);
}
let slotOwners: (VNode | undefined)[] = [];
let slotChildren: unknown[] = [];

/** Strings, numbers and arrays of them: children that compile to plain text. */
function primitiveChildren(children: unknown): boolean {
  if (typeof children === "string" || typeof children === "number") return true;
  if (!Array.isArray(children)) return false;
  for (let index = 0; index < children.length; index++) {
    const child = children[index];
    if (typeof child !== "string" && typeof child !== "number") return false;
  }
  return true;
}

function sameSlot(x: VNode, y: VNode, index: number): boolean {
  const p = x.props as Record<string, unknown>, q = y.props as Record<string, unknown>;
  const keys = Object.keys(p);
  if (keys.length !== Object.keys(q).length) return false;
  for (let k = 0; k < keys.length; k++) {
    const key = keys[k]!;
    if (key === "children") continue;
    if (!sameProp(key, p[key], q[key], q)) return false;
  }
  if (!hasOwn.call(q, "children") && hasOwn.call(p, "children")) return false;
  slotOwners[index] = y;
  if (sameData(p.children, q.children)) return true;
  if (!primitiveChildren(p.children) || !primitiveChildren(q.children)) return false;
  slotChildren[index] = q.children;
  return true;
}

/** The same VNode object on both sides: its slots keep their owners. */
function sameSlots(node: VNode): boolean {
  const index = slotOf(node);
  if (index >= 0) slotOwners[index] = node;
  const props = node.props as Record<string, unknown>;
  for (const key in props) if (!slotsIn(props[key])) return false;
  return true;
}

function slotsIn(value: unknown): boolean {
  if (typeof value !== "object" || value === null) return true;
  if (Array.isArray(value)) {
    for (let index = 0; index < value.length; index++) if (!slotsIn(value[index])) return false;
    return true;
  }
  return isVNodeLike(value) ? sameSlots(value) : true;
}

/** Whether a VNode's own type is pure: a pure element, or a component marked with {@link markPure}. */
export function pureRoot(vnode: VNode, pureElement: (vnode: VNode) => boolean): boolean {
  const type = vnode.type;
  return typeof type === "string" ? pureElement(vnode) : typeof type === "function" && (type as unknown as Record<symbol, unknown>)[PURE] === true;
}

/**
 * {@link sameVNode}, except that the VNodes in `slots` (text components or native texts, by
 * object) may have new primitive children. Fills `owners` with each slot's VNode in `b` and
 * `children` with its new children where they changed (undefined where they did not). False
 * when anything else differs, or a slot is not found in `b`.
 */
export function sameVNodeExceptText(
  a: VNode, b: VNode, pureElement: (vnode: VNode) => boolean,
  slots: readonly VNode[], owners: (VNode | undefined)[], children: unknown[], at?: CompareContext,
): boolean {
  const outerCheck = pureCheck, outerList = slotList, outerMap = slotMap, outerOwners = slotOwners, outerChildren = slotChildren, outerContext = context;
  pureCheck = pureElement;
  context = at;
  impure = false;
  slotList = slots; slotOwners = owners; slotChildren = children;
  if (slots.length > 8) {
    slotMap = new Map();
    for (let index = 0; index < slots.length; index++) slotMap.set(slots[index]!, index);
  } else slotMap = undefined;
  try {
    if (!sameNode(a, b)) return false;
    for (let index = 0; index < slots.length; index++) if (owners[index] === undefined) return false;
    return true;
  } finally {
    pureCheck = outerCheck; slotList = outerList; slotMap = outerMap; slotOwners = outerOwners; slotChildren = outerChildren; context = outerContext;
  }
}

/** Object.is on every own prop, like React.memo's default comparison. */
export function shallowEqual(previous: object, next: object): boolean {
  if (previous === next) return true;
  const a = previous as Record<string, unknown>;
  const b = next as Record<string, unknown>;
  const keys = Object.keys(a);
  if (keys.length !== Object.keys(b).length) return false;
  for (let index = 0; index < keys.length; index++) {
    const key = keys[index]!;
    if (!Object.is(a[key], b[key]) || !Object.prototype.hasOwnProperty.call(b, key)) return false;
  }
  return true;
}

/**
 * A component whose compiled subtree is reused while its props stay equal
 * (shallowly, or by `equal`), its position in the tree is the same, and the
 * theme, inherited font and form around it have not changed. A reused subtree
 * costs no rendering, no compiling and no diffing: an update touches only the
 * components whose props changed. Everything the component shows must come
 * from its props; reading module state inside it shows stale values.
 */
export function memo<P extends object>(render: (props: P) => VNode, equal: (previous: P, next: P) => boolean = shallowEqual): (props: P) => VNode {
  const component = (props: P) => render(props);
  (component as unknown as Record<symbol, MemoInfo<P>>)[MEMO] = { render, equal };
  Object.defineProperty(component, "name", { value: `memo(${render.name || "Component"})` });
  return component;
}

const LIVE = Symbol("tarve.template.live");

/**
 * A JSX subtree compiled at build time (packages/core/jsx-compile.ts): `render` builds
 * the subtree from its dynamic parts (`props`), which are only values the parent
 * computed, so the compiled subtree is reused while they are equal. Event handler
 * props (`events`) never force a recompile: the subtree calls whichever handler the
 * latest render passed.
 */
export function template<P extends Record<string, unknown>>(render: (props: P) => VNode, events: readonly string[] = []): (props: P) => VNode {
  const isEvent = new Set(events);
  type Live = { current: P };
  const equal = (previous: P, next: P): boolean => {
    if (previous === next) return true;
    const keys = Object.keys(next);
    if (keys.length !== Object.keys(previous).length) return false;
    for (let index = 0; index < keys.length; index++) {
      const key = keys[index]!;
      const a = previous[key], b = next[key];
      if (Object.is(a, b)) continue;
      if (isEvent.has(key) && typeof a === "function" && typeof b === "function") continue;
      return false;
    }
    const live = (previous as Record<symbol, Live | undefined>)[LIVE];
    if (live) {
      live.current = next;
      (next as Record<symbol, Live>)[LIVE] = live;
    }
    return true;
  };
  const component = (props: P): VNode => {
    if (!events.length) return render(props);
    const live: Live = { current: props };
    (props as Record<symbol, Live>)[LIVE] = live;
    const forwarded = { ...props };
    for (const name of events) {
      if (typeof props[name] === "function") (forwarded as Record<string, unknown>)[name] = (...args: unknown[]) => (live.current[name] as (...args: unknown[]) => unknown)(...args);
    }
    return render(forwarded);
  };
  (component as unknown as Record<symbol, MemoInfo<P>>)[MEMO] = { render: component, equal, template: true };
  return component;
}
