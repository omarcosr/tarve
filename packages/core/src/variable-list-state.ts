import type { VNode } from "./jsx-runtime";
import { currentRenderEpoch, currentRenderScope, onRenderScopeEnd } from "./render-scope";

export interface VariableListState {
  heights: Map<string, number>;
  effectiveOffset: number;
  lastExternalOffset?: number;
  anchorKey?: string;
  anchorInset: number;
  anchorEdge: "top" | "bottom";
  followingTail: boolean;
  lastFollowTail: boolean;
  scrollRequest?: { generation: number; index: number; offset: number; smooth: boolean };
  focusedKey?: string;
  retainedRow?: { key: string; index: number; vnode: VNode };
  logicalIndexByKey: Map<string, number>;
  keyByLogicalIndex: Map<number, string>;
  /** Upper bound on assigned indexes, even after a measurement is removed. */
  largestMeasuredIndex?: number;
  windowOffsets?: WindowOffsets;
  lastSeenEpoch: number;
  heightsVersion: number;
  layout?: VariableLayout;
}

interface WindowOffsets {
  start: number;
  end: number;
  count: number;
  estimate: number;
  before: number;
  after: number;
}

export interface VariableLayout {
  /** keyForItem's results, other values as their strings: a later render with the same keys is told without building tokens. */
  rawKeys: (string | number)[];
  /** Each key's index; number and string keys apart, so 5 and "5" are two keys. */
  numberIndex: NumberIndex;
  /** txiki.js: the numbers that are no property index, by their strings. */
  numberStrings?: Map<string, number>;
  stringIndex: Map<string, number>;
  /** The heights version once heights of keys outside the layout were dropped. */
  prunedVersion: number;
  prefix: Float64Array;
  estimatedItemHeight: number;
  heightsVersion: number;
}

export interface VariableListStore {
  states: Map<string, VariableListState>;
  nextScrollGeneration: number;
  lastSweepEpoch: number;
}

const VARIABLE_MEASUREMENT_LIMIT = 100_000;
const variableListStores = new WeakMap<object, VariableListStore>();

export function variableStore(): VariableListStore {
  const scope = currentRenderScope();
  const existing = variableListStores.get(scope);
  if (existing) return existing;
  const store: VariableListStore = { states: new Map(), nextScrollGeneration: 0, lastSweepEpoch: 0 };
  variableListStores.set(scope, store);
  onRenderScopeEnd(scope, epoch => dropAbsentLayouts(store, epoch));
  return store;
}

/**
 * A list a whole pass left out gives back its layout (8 MB for 100,000 items) once the pass ends;
 * its heights stay until variableState's sweep, as before.
 */
function dropAbsentLayouts(store: VariableListStore, epoch: number): void {
  for (const state of store.states.values()) if (state.lastSeenEpoch < epoch) state.layout = undefined;
}

export function variableState(store: VariableListStore, id: string): VariableListState {
  const epoch = currentRenderEpoch();
  if (epoch > store.lastSweepEpoch) {
    for (const [key, state] of store.states) {
      if (state.lastSeenEpoch < epoch - 1) store.states.delete(key);
    }
    store.lastSweepEpoch = epoch;
  }

  const existing = store.states.get(id);
  if (existing) {
    existing.lastSeenEpoch = epoch;
    return existing;
  }

  const state: VariableListState = {
    heights: new Map(),
    effectiveOffset: 0,
    anchorInset: 0,
    anchorEdge: "top",
    followingTail: false,
    lastFollowTail: false,
    logicalIndexByKey: new Map(),
    keyByLogicalIndex: new Map(),
    lastSeenEpoch: epoch,
    heightsVersion: 0,
    layout: undefined,
  };
  store.states.set(id, state);
  return state;
}

const EMPTY_PREFIX = new Float64Array(0);

export function itemToken(key: string | number): string {
  return typeof key === "number" ? `n:${key}` : `s:${key}`;
}

/**
 * The kept layout while every key of `items` still matches it, whether the array was mutated in
 * place or replaced by a copy; otherwise a new one, whose keys up to the first change are the
 * kept ones.
 */
export function itemLayout<T>(state: VariableListState, items: readonly T[], keyForItem: (item: T, index: number) => string | number): VariableLayout {
  const previous = state.layout;
  let rawKeys: (string | number)[];
  if (previous) {
    const previousRaw = previous.rawKeys;
    const shared = Math.min(previousRaw.length, items.length);
    let kept = 0;
    let raw: string | number = "";
    for (; kept < shared; kept++) {
      raw = keyForItem(items[kept]!, kept);
      if (raw !== previousRaw[kept]) break;
    }
    if (kept === items.length && kept === previousRaw.length) return previous;
    if (kept === previousRaw.length) return appendedLayout(state, previous, items, keyForItem);
    rawKeys = previousRaw.slice(0, kept);
    if (kept < shared) rawKeys[kept] = raw;
    for (let index = rawKeys.length; index < items.length; index++) rawKeys[index] = keyForItem(items[index]!, index);
  } else {
    rawKeys = items.map((item, index) => keyForItem(item, index));
  }
  return indexedLayout(state, rawKeys);
}

function indexedLayout(state: VariableListState, rawKeys: (string | number)[]): VariableLayout {
  const numberIndex: NumberIndex = NUMBER_KEYS_AS_PROPERTIES ? Object.create(null) as IndexRecord : new Map<number, number>();
  const numberStrings = NUMBER_KEYS_AS_PROPERTIES ? new Map<string, number>() : undefined;
  const stringIndex = new Map<string, number>();
  let indexKeys = 0;
  for (let index = 0; index < rawKeys.length; index++) {
    const raw = rawKeys[index]!;
    if (typeof raw !== "number") stringIndex.set(typeof raw === "string" ? raw : rawKeys[index] = `${raw}`, index);
    else if (!NUMBER_KEYS_AS_PROPERTIES) (numberIndex as Map<number, number>).set(raw, index);
    else if ((raw | 0) === raw && raw >= 0) {
      if ((numberIndex as IndexRecord)[raw] === undefined) indexKeys++;
      (numberIndex as IndexRecord)[raw] = index;
    } else numberStrings!.set(`${raw}`, index);
  }
  const numbers = NUMBER_KEYS_AS_PROPERTIES ? indexKeys + numberStrings!.size : (numberIndex as Map<number, number>).size;
  if (numbers + stringIndex.size !== rawKeys.length) throw new Error("Variable VirtualList requires unique keyForItem values");
  return state.layout = { rawKeys, numberIndex, numberStrings, stringIndex, prunedVersion: -1, prefix: EMPTY_PREFIX, estimatedItemHeight: 0, heightsVersion: -1 };
}

function setIndex(layout: VariableLayout, raw: string | number, index: number): void {
  if (typeof raw !== "number") layout.stringIndex.set(raw, index);
  else if (!NUMBER_KEYS_AS_PROPERTIES) (layout.numberIndex as Map<number, number>).set(raw, index);
  else if ((raw | 0) === raw && raw >= 0) (layout.numberIndex as IndexRecord)[raw] = index;
  else layout.numberStrings!.set(`${raw}`, index);
}

function deleteIndex(layout: VariableLayout, raw: string | number): void {
  if (typeof raw !== "number") layout.stringIndex.delete(raw);
  else if (!NUMBER_KEYS_AS_PROPERTIES) (layout.numberIndex as Map<number, number>).delete(raw);
  else if ((raw | 0) === raw && raw >= 0) delete (layout.numberIndex as IndexRecord)[raw];
  else layout.numberStrings!.delete(`${raw}`);
}

/**
 * Items appended after unchanged keys: the previous keys keep their indexes, so the previous
 * layout's keys and index maps take the new ones instead of being built again.
 */
function appendedLayout<T>(state: VariableListState, previous: VariableLayout, items: readonly T[], keyForItem: (item: T, index: number) => string | number): VariableLayout {
  const { rawKeys } = previous;
  const from = rawKeys.length;
  let index = from;
  try {
    for (; index < items.length; index++) {
      let raw = keyForItem(items[index]!, index);
      if (typeof raw !== "number" && typeof raw !== "string") raw = `${raw}`;
      if (indexedAt(previous, raw) !== undefined) throw new Error("Variable VirtualList requires unique keyForItem values");
      rawKeys[index] = raw;
      setIndex(previous, raw, index);
    }
  } catch (error) {
    // The previous layout stays cached: it must hold its own keys only for the next render.
    for (let added = from; added < index; added++) deleteIndex(previous, rawKeys[added]!);
    rawKeys.length = from;
    throw error;
  }
  const { numberIndex, numberStrings, stringIndex } = previous;
  return state.layout = { rawKeys, numberIndex, numberStrings, stringIndex, prunedVersion: -1, prefix: EMPTY_PREFIX, estimatedItemHeight: 0, heightsVersion: -1 };
}

function indexedAt(layout: VariableLayout, raw: string | number): number | undefined {
  if (typeof raw !== "number") return layout.stringIndex.get(raw);
  if (!NUMBER_KEYS_AS_PROPERTIES) return (layout.numberIndex as Map<number, number>).get(raw);
  return (raw | 0) === raw && raw >= 0 ? (layout.numberIndex as IndexRecord)[raw] : layout.numberStrings!.get(`${raw}`);
}

/** Whole numbers from 0 (-0 included, as for its token) to 2³¹ - 1 as property names. */
type IndexRecord = Record<number, number>;
type NumberIndex = Map<number, number> | IndexRecord;

/**
 * QuickJS (txiki.js, and the Android host, whose prelude defines `tjs` too) hashes a Map's number
 * keys by their float bits into few buckets: 10,000 small integers take 13 ms to insert there,
 * their strings 1.7 ms. Whole numbers from 0 to 2³¹ - 1 are properties of a prototype-less object
 * there, named without making strings: 1.2 ms with the duplicate check (100,000: 13 ms, against
 * 19 ms). Other numbers would be named by their strings twice, so they go to a Map by string.
 * Elsewhere a Map of numbers is the fastest.
 */
const NUMBER_KEYS_AS_PROPERTIES = "tjs" in globalThis;

/** The index of the item whose token is `token`. */
export function layoutIndex(layout: VariableLayout, token: string): number | undefined {
  if (token.charCodeAt(1) !== 58) return undefined;
  const kind = token.charCodeAt(0);
  const rest = token.slice(2);
  if (kind === 115) return layout.stringIndex.get(rest);
  if (kind !== 110) return undefined;
  const value = Number(rest);
  return `${value}` === rest ? indexedAt(layout, value) : undefined;
}

/** A changed measurement inside the loaded window only affects its local prefix. */
function invalidateWindowOffsets(state: VariableListState, index: number | undefined): void {
  const cached = state.windowOffsets;
  if (cached && index !== undefined && (index < cached.start || index >= cached.end)) state.windowOffsets = undefined;
}

/** Bounds checks are needed only if a measurement can be beyond the new end. */
export function pruneLogicalHeights(state: VariableListState, count: number): void {
  if ((state.largestMeasuredIndex ?? -1) < count) return;
  let largest = -1;
  for (const [key, index] of state.logicalIndexByKey) {
    if (index >= count) forgetHeight(state, key);
    else if (index > largest) largest = index;
  }
  state.largestMeasuredIndex = largest;
}

/** Exact offsets for the spacers around a provider window, reused while they stay valid. */
export function windowedOffsets(state: VariableListState, start: number, end: number, count: number, estimate: number): WindowOffsets {
  const cached = state.windowOffsets;
  if (cached?.start === start && cached.end === end && cached.count === count && cached.estimate === estimate) return cached;
  let beforeCorrection = 0;
  let afterCorrection = 0;
  for (const [key, index] of state.logicalIndexByKey) {
    const measured = state.heights.get(key);
    if (measured === undefined) continue;
    if (index < start) beforeCorrection += measured - estimate;
    else if (index >= end) afterCorrection += measured - estimate;
  }
  const before = start * estimate + beforeCorrection;
  const after = (count - end) * estimate + afterCorrection;
  return state.windowOffsets = { start, end, count, estimate, before, after };
}

export function forgetHeight(state: VariableListState, key: string): void {
  if (state.heights.delete(key)) state.heightsVersion++;
  const logicalIndex = state.logicalIndexByKey.get(key);
  state.logicalIndexByKey.delete(key);
  invalidateWindowOffsets(state, logicalIndex);
  if (logicalIndex !== undefined && state.keyByLogicalIndex.get(logicalIndex) === key) {
    state.keyByLogicalIndex.delete(logicalIndex);
  }
}

function setLogicalIndex(state: VariableListState, key: string, logicalIndex: number): void {
  const previousKey = state.keyByLogicalIndex.get(logicalIndex);
  if (previousKey === key) return;
  if (previousKey !== undefined) state.logicalIndexByKey.delete(previousKey);
  const previousIndex = state.logicalIndexByKey.get(key);
  invalidateWindowOffsets(state, previousIndex);
  invalidateWindowOffsets(state, logicalIndex);
  if (previousIndex !== undefined && previousIndex !== logicalIndex
    && state.keyByLogicalIndex.get(previousIndex) === key) {
    state.keyByLogicalIndex.delete(previousIndex);
  }
  state.logicalIndexByKey.set(key, logicalIndex);
  state.keyByLogicalIndex.set(logicalIndex, key);
  state.largestMeasuredIndex = Math.max(state.largestMeasuredIndex ?? -1, logicalIndex);
}

export function observeLogicalKey(state: VariableListState, key: string, logicalIndex: number): void {
  const previousKey = state.keyByLogicalIndex.get(logicalIndex);
  if (previousKey === key) return;
  if (state.heights.has(key)) setLogicalIndex(state, key, logicalIndex);
  else if (previousKey !== undefined) {
    state.logicalIndexByKey.delete(previousKey);
    state.keyByLogicalIndex.delete(logicalIndex);
    invalidateWindowOffsets(state, logicalIndex);
  }
}

export function rememberHeight(state: VariableListState, key: string, height: number, logicalIndex?: number): void {
  const previous = state.heights.get(key);
  if (previous !== undefined) state.heights.delete(key);
  else if (state.heights.size >= VARIABLE_MEASUREMENT_LIMIT) {
    const oldest = state.heights.keys().next().value as string | undefined;
    if (oldest !== undefined) forgetHeight(state, oldest);
  }
  state.heights.set(key, height);
  if (previous !== height) {
    state.heightsVersion++;
    if (state.windowOffsets) invalidateWindowOffsets(state, state.logicalIndexByKey.get(key));
  }
  if (logicalIndex !== undefined) setLogicalIndex(state, key, logicalIndex);
}
