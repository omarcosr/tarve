import { describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { NativeCommand, NativeEvent, SceneDocument } from "./protocol";
import { createApp } from "./app";
import type { NativeBridge } from "./bridge";
import { Text, Window } from "./components";
import { batch, computed, effect, onCleanup, signal, untrack } from "./signal";

class FakeBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  document?: SceneDocument;
  start(document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.document = document;
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void { this.commands.push(command); }
  join(): void {}
}

const flush = () => new Promise(resolve => setTimeout(resolve, 0));

describe("computed", () => {
  test("a frozen signal among many sources is tracked, and later runs keep hearing what they read", () => {
    const many = Array.from({ length: 20 }, (_, index) => signal(index));
    Object.freeze(many[3]);
    let sum = 0;
    effect(() => { sum = many.reduce((total, source) => total + source.value, 0); });
    expect(sum).toBe(190);
    many[3]!.value = 103;
    expect(sum).toBe(290);

    const others = Array.from({ length: 17 }, (_, index) => signal(index));
    const x = signal(0), flag = signal(true);
    const inner = computed(() => others.slice(0, 16).reduce((total, source) => total + source.value, 0) + (flag.value ? x.value : 0));
    let seen = -1;
    effect(() => { others.forEach(source => source.value); seen = x.value; inner.value; });
    x.value = 1;
    flag.value = false;
    x.value = 5;
    expect(seen).toBe(5);
  });

  test("is computed on first read, cached until a signal it read changes", () => {
    const count = signal(2);
    let runs = 0;
    const doubled = computed(() => { runs++; return count.value * 2; });
    expect(runs).toBe(0);
    expect(doubled.value).toBe(4);
    expect(doubled.value).toBe(4);
    expect(runs).toBe(1);
    count.value = 3;
    expect(runs).toBe(1);
    expect(doubled.value).toBe(6);
    expect(runs).toBe(2);
    // A change that comes back before the next read computes nothing.
    count.value = 4;
    count.value = 3;
    expect(doubled.value).toBe(6);
    expect(runs).toBe(2);
  });

  test("depends on what its last computation read", () => {
    const useA = signal(true);
    const a = signal("a1");
    const b = signal("b1");
    let runs = 0;
    const picked = computed(() => { runs++; return useA.value ? a.value : b.value; });
    const seen: string[] = [];
    const stop = effect(() => { seen.push(picked.value); });
    b.value = "b2";
    expect(runs).toBe(1);
    useA.value = false;
    expect(seen).toEqual(["a1", "b2"]);
    a.value = "a2";
    expect(runs).toBe(2);
    b.value = "b3";
    expect(seen).toEqual(["a1", "b2", "b3"]);
    stop();
  });

  test("a diamond is glitch-free: an effect sees every computed after one change, and runs once per batch", () => {
    const first = signal("Ada");
    const last = signal("Lovelace");
    const upper = computed(() => first.value.toUpperCase());
    const full = computed(() => `${first.value} ${last.value}`);
    const seen: string[] = [];
    const stop = effect(() => { seen.push(`${upper.value}|${full.value}`); });
    first.value = "Grace";
    batch(() => { first.value = "Alan"; last.value = "Turing"; });
    expect(seen).toEqual(["ADA|Ada Lovelace", "GRACE|Grace Lovelace", "ALAN|Alan Turing"]);
    stop();
  });

  test("a recomputation to the same value runs nothing downstream", () => {
    const count = signal(1);
    const parity = computed(() => count.value % 2);
    let downstream = 0;
    const label = computed(() => { downstream++; return parity.value ? "odd" : "even"; });
    let effects = 0;
    const stop = effect(() => { effects++; void label.value; });
    count.value = 3;
    expect(downstream).toBe(1);
    expect(effects).toBe(1);
    count.value = 4;
    expect(label.value).toBe("even");
    expect(downstream).toBe(2);
    expect(effects).toBe(2);
    stop();
  });

  test("an error it throws is thrown to each reader until a source changes", () => {
    const divisor = signal(0);
    let runs = 0;
    const ratio = computed(() => { runs++; if (divisor.value === 0) throw new Error("division by zero"); return 10 / divisor.value; });
    expect(() => ratio.value).toThrow("division by zero");
    expect(() => ratio.value).toThrow("division by zero");
    expect(runs).toBe(1);
    divisor.value = 5;
    expect(ratio.value).toBe(2);
  });

  test("a computed bound to a text updates it without a render", async () => {
    const bridge = new FakeBridge();
    const items = signal(["a", "b"]);
    const total = computed(() => `${items.value.length} items`);
    let renders = 0;
    const app = createApp(() => { renders++; return <Window><Text id="total">{total}</Text></Window>; }, { bridge });
    await app.ready;
    bridge.commands.length = 0;
    items.value = ["a", "b", "c"];
    await flush();
    expect(renders).toBe(1);
    expect(bridge.commands).toEqual([{ type: "setNodes", nodes: [{ id: "total", text: "3 items" }] }]);
    // A change of the source that leaves the computed as it was sends nothing.
    bridge.commands.length = 0;
    items.value = ["x", "y", "z"];
    await flush();
    expect(bridge.commands).toEqual([]);
    app.close();
  });
});

describe("effect", () => {
  test("runs now, again after each change of what it read, and its cleanup runs before each rerun and on dispose", () => {
    const count = signal(0);
    const log: string[] = [];
    const stop = effect(() => {
      const seen = count.value;
      log.push(`run ${seen}`);
      onCleanup(() => log.push(`onCleanup ${seen}`));
      return () => log.push(`cleanup ${seen}`);
    });
    count.value = 1;
    stop();
    count.value = 2;
    expect(log).toEqual(["run 0", "cleanup 0", "onCleanup 0", "run 1", "cleanup 1", "onCleanup 1"]);
  });

  test("runs once per batch, after the batch", () => {
    const a = signal(1);
    const b = signal(2);
    const sums: number[] = [];
    const stop = effect(() => { sums.push(a.value + b.value); });
    batch(() => {
      a.value = 10;
      b.value = 20;
      expect(sums).toEqual([3]);
    });
    expect(sums).toEqual([3, 30]);
    stop();
  });

  test("a write whose subscriber throws still tells the later ones and runs the effects it changed, then throws the first error, alone or in a batch", () => {
    for (const batched of [false, true]) {
      const count = signal(0), other = signal(0);
      const seen = { before: -1, after: -1, other: -1 };
      const heard: string[] = [];
      const stops = [effect(() => { seen.before = count.value; })];
      count.subscribe(() => { throw new Error("first failed"); });
      count.subscribe(() => { heard.push("later"); throw new Error("later failed"); });
      stops.push(effect(() => { seen.after = count.value; }), effect(() => { seen.other = other.value; }));
      expect(() => batched ? batch(() => { count.value = 1; other.value = 1; }) : count.value = 1).toThrow("first failed");
      expect(heard).toEqual(["later"]);
      expect(seen).toEqual({ before: 1, after: 1, other: batched ? 1 : 0 });
      for (const stop of stops) stop();
    }
  });

  test("untrack and peek read without depending", () => {
    const tracked = signal(1);
    const quiet = signal(1);
    let runs = 0;
    const stop = effect(() => { runs++; void tracked.value; void untrack(() => quiet.value); void quiet.peek(); });
    quiet.value = 2;
    expect(runs).toBe(1);
    tracked.value = 2;
    expect(runs).toBe(2);
    stop();
  });

  test("an effect created inside another is disposed when the outer one reruns or is disposed", () => {
    const outer = signal(0);
    const inner = signal(0);
    const log: string[] = [];
    const stop = effect(() => {
      const round = outer.value;
      effect(() => {
        log.push(`inner ${round}:${inner.value}`);
        return () => log.push(`inner cleanup ${round}`);
      });
    });
    inner.value = 1;
    outer.value = 1;
    inner.value = 2;
    stop();
    inner.value = 3;
    expect(log).toEqual(["inner 0:0", "inner cleanup 0", "inner 0:1", "inner cleanup 0", "inner 1:1", "inner cleanup 1", "inner 1:2", "inner cleanup 1"]);
  });

  test("an effect that writes a signal it read runs again after its run, the first run as every later one", () => {
    const count = signal(0);
    let runs = 0;
    const stop = effect(() => {
      runs++;
      if (count.value < 3) count.value = count.value + 1;
    });
    expect([count.value, runs]).toEqual([3, 4]);
    count.value = 0;
    expect([count.value, runs]).toEqual([3, 8]);
    stop();
  });

  test("an effect that keeps changing what it reads fails when it is created, and is disposed", () => {
    const count = signal(0);
    let runs = 0;
    expect(() => effect(() => { runs++; count.value = count.value + 1; })).toThrow(/kept changing/);
    const after = runs;
    count.value = 0;
    expect(runs).toBe(after);
  });

  test("an effect that starts changing what it reads on a later write stops after 100 runs, its error thrown to the writer once", () => {
    const mode = signal(false);
    const count = signal(0);
    let runs = 0;
    effect(() => {
      runs++;
      const value = count.value;
      if (mode.value) count.value = value + 1;
    });
    runs = 0;
    expect(() => { mode.value = true; }).toThrow(new Error("An effect kept changing the signals it reads for 100 runs"));
    expect(runs).toBe(100);
    mode.value = false;
    count.value = 0;
    expect(runs).toBe(100);
  });

  test("an effect that disposes itself while it runs runs no more, and what that run registered cleans up", () => {
    const count = signal(0);
    const log: string[] = [];
    const stop: () => void = effect(() => {
      const seen = count.value;
      log.push(`run ${seen}`);
      if (seen === 1) stop();
      onCleanup(() => log.push(`cleanup ${seen}`));
      return () => log.push(`returned cleanup ${seen}`);
    });
    count.value = 1;
    count.value = 2;
    expect(log).toEqual(["run 0", "returned cleanup 0", "cleanup 0", "run 1", "returned cleanup 1", "cleanup 1"]);
  });

  test("an effect created while a computed computes is disposed when it computes again", () => {
    const source = signal(0);
    const other = signal(0);
    const log: string[] = [];
    const derived = computed(() => {
      const round = source.value;
      effect(() => {
        log.push(`inner ${round}:${other.value}`);
        return () => log.push(`inner cleanup ${round}`);
      });
      return round;
    });
    expect(derived.value).toBe(0);
    source.value = 1;
    expect(derived.value).toBe(1);
    other.value = 1;
    expect(log).toEqual(["inner 0:0", "inner cleanup 0", "inner 1:0", "inner cleanup 1", "inner 1:1"]);
  });
});

describe("dependency tracking", () => {
  test("a computed reading a failed computed is not computed again by writes to other signals", () => {
    const fails = signal(true);
    const unrelated = signal(0);
    const broken = computed(() => { if (fails.value) throw new Error("broken"); return 1; });
    let runs = 0;
    const safe = computed(() => {
      runs++;
      try { return broken.value; } catch { return 0; }
    });
    expect([safe.value, runs]).toEqual([0, 1]);
    unrelated.value = 1;
    expect([safe.value, runs]).toEqual([0, 1]);
    fails.value = false;
    expect([safe.value, runs]).toEqual([1, 2]);
  });

  test("a computed reading many signals keeps them when another reading many of the same computes while it does", () => {
    const shared = Array.from({ length: 30 }, (_, index) => signal(index));
    const withInner = signal(true);
    const inner = computed(() => {
      let sum = 0;
      for (const source of shared) sum += source.value;
      return sum;
    });
    const outer = computed(() => {
      let sum = 0;
      for (let index = 0; index < 20; index++) sum += shared[index]!.value;
      return withInner.value ? sum + inner.value : sum;
    });
    const seen: number[] = [];
    const stop = effect(() => { seen.push(outer.value); });
    shared[0]!.value = 100;
    withInner.value = false;
    shared[5]!.value = 1000;
    expect(seen).toEqual([625, 825, 290, 1285]);
    stop();
  });

  test("the time to track grows linearly with the signals a computation reads", () => {
    const recompute = (count: number) => {
      const sources = Array.from({ length: count }, (_, index) => signal(index));
      const total = computed(() => {
        let sum = 0;
        for (const source of sources) sum += source.value;
        return sum;
      });
      const stop = effect(() => { void total.value; });
      let best = Infinity;
      for (let round = 1; round <= 3; round++) {
        const start = performance.now();
        sources[round]!.value = -round;
        best = Math.min(best, performance.now() - start);
      }
      stop();
      return best;
    };
    recompute(4000);
    // 16 times the sources: about 16 times the time when linear, 256 when quadratic.
    expect(recompute(64000) / recompute(4000)).toBeLessThan(64);
  });

  // QuickJS (txiki.js, Android) has Sets that slow down as they grow: the same there.
  const tjs = Bun.which("tjs");
  test.skipIf(!tjs)("the time to track grows linearly with the signals a computation reads on QuickJS (txiki.js)", async () => {
    const dir = mkdtempSync(join(tmpdir(), "tarve-tracking-qjs-"));
    try {
      const entry = join(dir, "entry.ts");
      await Bun.write(entry, `import { computed, effect, signal } from ${JSON.stringify(join(import.meta.dir, "signal.ts"))};
const recompute = (count: number) => {
  const sources = Array.from({ length: count }, (_, index) => signal(index));
  const total = computed(() => {
    let sum = 0;
    for (const source of sources) sum += source.value;
    return sum;
  });
  const stop = effect(() => { void total.value; });
  let best = Infinity;
  for (let round = 1; round <= 3; round++) {
    const start = performance.now();
    sources[round]!.value = -round;
    best = Math.min(best, performance.now() - start);
  }
  stop();
  return best;
};
recompute(2000);
console.log(recompute(32000) / recompute(2000));`);
      const built = await Bun.build({ entrypoints: [entry], outdir: dir, target: "browser", format: "esm" });
      expect(built.success).toBe(true);
      const run = Bun.spawnSync([tjs!, "run", built.outputs[0]!.path]);
      expect(run.stderr.toString()).toBe("");
      // 16 times the sources: about 16 times the time when linear; a Set of them made it 50 or more.
      expect(Number(run.stdout.toString())).toBeLessThan(32);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
