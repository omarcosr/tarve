// A view rendered without a window, as an app renders it: one render scope, component instances
// that mount and clean up, handlers fired by node id, timers let run, a viewport that changes.
import { jsx } from "../../../packages/core/src/jsx-runtime";
import { commitOwners } from "../../../packages/core/src/lifecycle";
import { compileTree, invalidateMemos, type CompiledTree } from "../../../packages/core/src/reconciler";
import { withRenderScope } from "../../../packages/core/src/render-scope";
import type { VirtualClock } from "./clock";
import type { Step } from "./fixture";

/** Child indices from the root to the node with `id` (`[]` is the root). */
export function positionOf(root: { id: string; children?: unknown[] }, id: string): number[] | undefined {
  if (root.id === id) return [];
  const children = (root.children ?? []) as { id: string; children?: unknown[] }[];
  for (let index = 0; index < children.length; index++) {
    const found = positionOf(children[index]!, id);
    if (found) return [index, ...found];
  }
  return undefined;
}

export class Headless {
  private scope = {};
  private tree!: CompiledTree;
  private stale = false;
  private readonly errors: unknown[] = [];
  private readonly host = {
    update: () => { this.stale = true; },
    report: (error: unknown) => { this.errors.push(error); },
  };

  /**
   * Its components live in a render scope of its own, as an app's do: they keep their instance from
   * render to render, mount, and drop when they go. `clock`: what its `advance` steps move on (the
   * event check's virtual clock), else real time passes.
   */
  constructor(private readonly view: () => unknown, private viewport?: { width: number; height: number }, private readonly clock?: VirtualClock) {
    this.render();
  }

  get document(): unknown {
    return this.tree.document;
  }

  /** Each node with handlers, in document order, with its kind, its text, its control's role and the names of its handlers. */
  handlerNodes(): { id: string; kind: string; text?: string; role?: string; handlers: string[] }[] {
    const out: { id: string; kind: string; text?: string; role?: string; handlers: string[] }[] = [];
    const visit = (node: { id: string; kind: string; text?: string; control?: { role?: string }; children?: unknown[] }) => {
      const handlers = this.tree.handlers.get(node.id) as Record<string, unknown> | undefined;
      const names = handlers ? Object.keys(handlers).filter(name => typeof handlers[name] === "function") : [];
      if (names.length) out.push({ id: node.id, kind: node.kind, ...node.text === undefined ? {} : { text: node.text }, ...node.control?.role === undefined ? {} : { role: node.control.role }, handlers: names });
      for (const child of (node.children ?? []) as typeof node[]) visit(child);
    };
    visit(this.tree.document.root as never);
    return out;
  }

  private render(): void {
    for (let pass = 0; ; pass++) {
      this.stale = false;
      // Its own scope (compileTree's renderScope, which holds its components and its memo store),
      // and no automatic memo: every render compiles the whole view, so text bound to a signal
      // shows its current value, as the app's bindings set it natively.
      const autoMemo = process.env.TARVE_AUTO_MEMO;
      process.env.TARVE_AUTO_MEMO = "0";
      try {
        this.tree = withRenderScope(this.scope, () => compileTree(jsx(this.view as never, {}), false, "auto", [], this.scope, true, this.viewport));
      } finally {
        if (autoMemo === undefined) delete process.env.TARVE_AUTO_MEMO;
        else process.env.TARVE_AUTO_MEMO = autoMemo;
      }
      commitOwners(this.scope, this.host);
      if (this.errors.length) throw this.errors[0];
      if (!this.stale) return;
      if (pass === 20) throw new Error("the view asked to render again 20 times in a row");
    }
  }

  /** Renders again (after the app changed a signal the view reads). */
  refresh(): void {
    this.render();
  }

  /** Runs a step and renders again; what a fire step records for the Rust side. */
  async step(step: Step): Promise<Record<string, unknown>> {
    if ("fire" in step) {
      const handlers = this.tree.handlers.get(step.fire) as Record<string, ((...args: unknown[]) => unknown) | undefined> | undefined;
      const handler = handlers?.[step.handler];
      if (typeof handler !== "function") {
        throw new Error(`no ${step.handler} on #${step.fire} (handlers: ${handlers ? Object.keys(handlers).filter(k => typeof handlers[k] === "function").join(", ") || "none" : "no node with handlers has that id"})`);
      }
      const position = positionOf(this.tree.document.root as never, step.fire);
      if (!position) throw new Error(`#${step.fire} has handlers but is not in the document`);
      invalidateMemos(this.scope, step.fire);
      await handler(...(step.args ?? []));
      this.render();
      return { fire: { target: step.fire, position, handler: step.handler, args: step.args ?? [] } };
    }
    if ("advance" in step) {
      if (this.clock) this.clock.advance(step.advance);
      else await Bun.sleep(step.advance);
      this.render();
      return { advance: step.advance };
    }
    this.viewport = step.resize;
    this.render();
    return { resize: step.resize };
  }
}
