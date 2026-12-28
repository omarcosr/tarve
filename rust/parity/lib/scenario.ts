import type { Action } from "./events";
import type { Step } from "./fixture";

/** One scenario of a generated TSX module (rust/parity/generated/**). */
export interface GeneratedScenario {
  name: string;
  /** The fixture source it came from, relative to the repository. */
  source: string;
  steps: Step[];
  viewport?: { width: number; height: number };
  /** A sweep's instances: the label of each child of its window after the sweep target. */
  instances?: string[];
  /**
   * A matrix sweep's instances one by one and its window around given children (`make` is the
   * window around all of them): what rust/parity/dump.tsx leaves out an instance TSX cannot render by.
   */
  parts?: (() => unknown)[];
  window?: (children: unknown[]) => unknown;
  /** An event check scenario (generated/events): driven by `script`, else lib/events.ts's generic plan. */
  events?: true;
  script?: Action[];
  /** Runs the setup once and returns the view, which renders on every render. */
  make: () => () => unknown;
}

/**
 * One case of the reactive check (rust/parity/generated/reactive/**): the fixture's base with props
 * bound to `phase` (one prop A while it is 0, B after; for an absent case none, then A; a pair, a
 * prop and a reactive `style` changing in turn), or a structural change (`fixture` empty: always run).
 */
export interface ReactiveCase {
  fixture: string;
  name: string;
  absent: boolean;
  /** The phases it goes through: mounted at the first, then set to each next one. */
  steps: number[];
  view: (phase: { value: number }) => unknown;
}
