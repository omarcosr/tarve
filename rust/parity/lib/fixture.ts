// What a fixture source (rust/parity/fixtures/**.tsx) declares. The markup in it is shared by both
// sides: rust/parity/generate.ts turns each scenario into a TSX module and a Rust `view!` module.

/** Something done to a rendered scenario before its document is taken again. */
export type Step =
  /** Calls `handler` (a compiled handler: onClick, onChange…) of the node `target` (an explicit id). */
  | { fire: string; handler: string; args?: unknown[] }
  /** Lets `ms` milliseconds pass (timers, motion), then renders again. */
  | { advance: number }
  /** The window's viewport changes (breakpoints), then renders again. */
  | { resize: { width: number; height: number } };

export const fire = (target: string, handler: string, ...args: unknown[]): Step => args.length ? { fire: target, handler, args } : { fire: target, handler };
export const advance = (ms: number): Step => ({ advance: ms });
export const resize = (width: number, height: number): Step => ({ resize: { width, height } });

/**
 * A scenario's view. An expression body is the markup; a block body is setup (`const x =
 * signal(…)`, run once per run, as a Rust component body is) followed by `return markup`. Markup
 * whose root is not a `<Window>` is wrapped in an 800×600 one titled with the scenario's name.
 */
export type Render = () => unknown;
export interface ScenarioSpec {
  render: Render;
  steps?: Step[];
  /** The viewport of the first render (breakpoints); the Window's size otherwise. */
  viewport?: { width: number; height: number };
}

export interface SweepSpec {
  /** Props left out of the sweep, each with why (and where it is covered instead). */
  skip?: Record<string, string>;
  /**
   * Sample values for props whose type gives none (or a better one): a literal, or markup text
   * (for `children`, what goes inside the base; `rust` when its view! form differs).
   */
  samples?: Record<string, string | number | boolean | { markup: string; rust?: string }>;
  /** One document per instance: for a surface a window holds once (a TitleBar, a menu bar) or whose ids are fixed. */
  split?: boolean;
}

export interface FixtureSpec {
  /**
   * The surface with only what it needs (required props, children). The sweep renders it once per
   * prop the inventory lists for the surface (once per value of a union), with that prop added.
   */
  base?: Render;
  sweep?: SweepSpec;
  /** Props no scenario and no sweep instance can carry, each with why. */
  uncovered?: Record<string, string>;
  scenarios: Record<string, Render | ScenarioSpec>;
}

export interface Fixture extends FixtureSpec {
  /** `div` for an intrinsic element, `Button` for a component. */
  surface: string;
}

export function fixture(surface: string, spec: FixtureSpec): Fixture {
  return { surface, ...spec };
}
