// The event check (TARVE_PARITY_EVENTS, generated/events): each scenario is driven with events on
// TSX when rust/parity/dump.tsx writes the golden, from the handlers its rendered nodes hold at each
// step, and Rust replays the same steps at the same tree positions. A fixture's pass gets the
// generic plan below; a rows scenario its own `script`. Timers run only where a step lets time pass,
// on both sides by the same virtual time (lib/clock.ts; Rust's `Headless::advance`).
import { withCanvasOps } from "./canvas-list";
import { VirtualClock } from "./clock";
import { compareDocuments } from "./compare";
import type { Step } from "./fixture";
import { Headless } from "./headless";

/** The keys sent to a node that reads keys (menus, lists, roving focus), in order. */
export const KEYS = ["ArrowDown", "ArrowUp", "ArrowLeft", "ArrowRight", "Home", "End", "Enter", "Space", "Tab", "Shift+Tab", "Escape"];
/** The handlers the generic plan fires: a fixture's pass gives its target each of them it takes. */
export const PLAN_HANDLERS = ["onFocus", "onBlur", "onChange", "onValueChange", "onHover", "onClick", "onKeyDown", "onEscape", "onOutsideClick"];
/** The virtual time a step lets pass, where timers may run (a tooltip's delay, a toast, a debounce). */
export const TIMERS_MS = 1000;

/**
 * The `nth` (from 0; negative from the end) in document order of the nodes holding handler `has`
 * (and of `kind`, of a control of `role`, and whose text starts with `text`, when given).
 */
export interface Pick { has: string; nth: number; kind?: string; role?: string; text?: string }
/** A step of a scenario's own script: a handler fired at a picked node, or time let pass. */
export type Action = { pick: Pick; handler: string; args?: unknown[] } | { advance: number };

export interface EventRun {
  /** Each step as the golden records it (`fire` with the target's position). */
  steps: Record<string, unknown>[];
  /** The first document, then one after each step. */
  documents: unknown[];
  /** The step TSX failed at (the steps before it stand). */
  stopped?: string;
  /** Why TSX does not replay its own steps the same way: then the scenario is no reference. */
  unstable?: string;
}

class Stop extends Error {}
const message = (error: unknown) => String((error as Error)?.message ?? error).split("\n")[0]!;

/** One run of a scenario: its steps taken on a fresh session, and what each gave. */
class Driver {
  readonly steps: Record<string, unknown>[] = [];
  readonly documents: unknown[];
  readonly taken: Step[] = [];
  stopped: string | undefined;

  constructor(readonly session: Headless) {
    this.documents = [withCanvasOps(structuredClone(session.document))];
  }

  async step(step: Step): Promise<void> {
    try {
      this.steps.push(await this.session.step(step));
    } catch (error) {
      const what = "fire" in step ? `${step.handler}(${(step.args ?? []).map(a => JSON.stringify(a)).join(", ")}) at #${step.fire}` : JSON.stringify(step);
      this.stopped = `${what}: ${message(error)}`;
      throw new Stop();
    }
    this.taken.push(step);
    this.documents.push(withCanvasOps(structuredClone(this.session.document)));
  }

  fire(id: string, handler: string, ...args: unknown[]): Promise<void> {
    return this.step(args.length ? { fire: id, handler, args } : { fire: id, handler });
  }

  /** The first node holding `handler`, in document order. */
  first(handler: string): string | undefined {
    return this.session.handlerNodes().find(node => node.handlers.includes(handler))?.id;
  }

  /** `id` while a node of that id still holds `handler`. */
  still(id: string | undefined, handler: string): string | undefined {
    return id !== undefined && this.session.handlerNodes().some(node => node.id === id && node.handlers.includes(handler)) ? id : undefined;
  }

  pick(pick: Pick): string {
    const { has, nth, kind, role, text } = pick;
    const holding = this.session.handlerNodes().filter(node => node.handlers.includes(has) && (kind === undefined || node.kind === kind) && (role === undefined || node.role === role) && (text === undefined || node.text?.startsWith(text)));
    const node = holding[nth < 0 ? holding.length + nth : nth];
    if (!node) throw new Error(`no node for ${JSON.stringify(pick)} (${holding.length} such nodes)`);
    return node.id;
  }
}

/**
 * The generic plan, each step where a node holds its handler: focus, typing ("a", then "ab"), a
 * value set, hovering (time passing), a press, each of `KEYS` at a node reading keys, closing
 * (Escape, else an outside click), leaving, time passing, blur.
 */
async function generic(d: Driver): Promise<void> {
  const focused = d.first("onFocus");
  if (focused) await d.fire(focused, "onFocus");
  let changed = d.first("onChange");
  if (changed) {
    await d.fire(changed, "onChange", "a");
    changed = d.still(changed, "onChange") ?? d.first("onChange");
    if (changed) await d.fire(changed, "onChange", "ab");
  }
  let valued = d.first("onValueChange");
  if (valued) {
    await d.fire(valued, "onValueChange", 1);
    valued = d.still(valued, "onValueChange") ?? d.first("onValueChange");
    if (valued) await d.fire(valued, "onValueChange", 2);
  }
  const hovered = d.first("onHover");
  if (hovered) {
    await d.fire(hovered, "onHover", true);
    await d.step({ advance: TIMERS_MS });
  }
  const pressed = d.first("onClick");
  if (pressed) await d.fire(pressed, "onClick");
  let keyed = d.first("onKeyDown");
  for (const key of KEYS) {
    keyed = d.still(keyed, "onKeyDown") ?? d.first("onKeyDown");
    if (!keyed) break;
    await d.fire(keyed, "onKeyDown", key);
  }
  const escape = d.first("onEscape");
  const outside = escape ? undefined : d.first("onOutsideClick");
  if (escape) await d.fire(escape, "onEscape");
  else if (outside) await d.fire(outside, "onOutsideClick");
  const left = d.still(hovered, "onHover");
  if (left) await d.fire(left, "onHover", false);
  await d.step({ advance: TIMERS_MS });
  const blurred = d.still(focused, "onBlur");
  if (blurred) await d.fire(blurred, "onBlur");
}

async function scripted(d: Driver, script: Action[]): Promise<void> {
  for (const action of script) {
    if ("advance" in action) await d.step({ advance: action.advance });
    else await d.fire(d.pick(action.pick), action.handler, ...action.args ?? []);
  }
}

async function run(view: () => unknown, viewport: { width: number; height: number } | undefined, plan: (d: Driver) => Promise<void>): Promise<Driver> {
  const clock = new VirtualClock();
  clock.install();
  try {
    const d = new Driver(new Headless(view, viewport, clock));
    try { await plan(d); } catch (error) { if (!(error instanceof Stop)) throw error; }
    return d;
  } finally {
    clock.uninstall();
  }
}

/**
 * Drives a scenario (`make` runs its setup and gives its view) with its script, or the generic
 * plan, then takes the same steps again on a fresh one: TSX must give the same documents.
 */
export async function runEvents(make: () => () => unknown, viewport: { width: number; height: number } | undefined, script?: Action[]): Promise<EventRun> {
  const first = await run(make(), viewport, d => script ? scripted(d, script) : generic(d));
  const again = await run(make(), viewport, async d => { for (const step of first.taken) await d.step(step); });
  let unstable: string | undefined;
  if (again.stopped) unstable = `the same steps again stop at ${again.stopped}`;
  for (let i = 0; i < first.documents.length && !unstable; i++) {
    const difference = compareDocuments(first.documents[i], again.documents[i]);
    if (difference) unstable = `document ${i} differs the second time: ${difference.path}: ${difference.why}`;
  }
  return { steps: first.steps, documents: first.documents, ...first.stopped ? { stopped: first.stopped } : {}, ...unstable ? { unstable } : {} };
}
