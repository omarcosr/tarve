import { afterEach, describe, expect, test } from "bun:test";
import { Column, Input, Pressable, Text, View } from "@tarve/core";
import { cleanup, fireEvent, installClock, render } from "./index";

afterEach(cleanup);

const realSetTimeout = setTimeout;
const realDate = Date;

describe("installClock", () => {
  test("timers fire in time order, each followed by the microtasks it queued; intervals repeat", async () => {
    const clock = installClock();
    const log: string[] = [];
    setTimeout(() => log.push("t10"), 10);
    setTimeout(() => {
      log.push("t5");
      queueMicrotask(() => log.push("m5"));
      setTimeout(() => log.push("t5+0"), 0);
    }, 5);
    const interval = setInterval(() => log.push(`i${clock.elapsed}`), 4);
    const cleared = setTimeout(() => log.push("never"), 6);
    clearTimeout(cleared);
    await clock.advance(12);
    expect(log).toEqual(["i4", "t5", "m5", "t5+0", "i8", "t10", "i12"]);
    expect(clock.elapsed).toBe(12);
    clearInterval(interval);
    expect(clock.pending).toBe(0);
  });

  test("an immediate set in a timer runs after the timers due with it and before a 0 ms timeout set beside it", async () => {
    const clock = installClock();
    const log: string[] = [];
    setTimeout(() => {
      log.push("first");
      setTimeout(() => log.push("timeout 0"), 0);
      setImmediate(() => log.push("immediate"));
      clearImmediate(setImmediate(() => log.push("cleared")));
    }, 5);
    setTimeout(() => log.push("second"), 5);
    await clock.advance(5);
    expect(log).toEqual(["first", "second", "immediate"]);
    await clock.advance(1);
    expect(log).toEqual(["first", "second", "immediate", "timeout 0"]);
  });

  test("a 0 ms delay waits 1 ms: a 1 ms timeout set before it fires first", async () => {
    const clock = installClock();
    const log: string[] = [];
    setTimeout(() => log.push("1 ms"), 1);
    setTimeout(() => log.push("0 ms"), 0);
    await clock.advance(1);
    expect(log).toEqual(["1 ms", "0 ms"]);
  });

  test("advancing through a thousand timers takes milliseconds, not a real timer's wait for each", async () => {
    const realNow = performance.now.bind(performance);
    const clock = installClock();
    let fired = 0;
    const interval = setInterval(() => fired++, 1);
    const start = realNow();
    await clock.advance(1000);
    const took = realNow() - start;
    clearInterval(interval);
    expect(fired).toBe(1000);
    expect(took).toBeLessThan(500);
  });

  test("Date and performance.now follow the clock, from the date asked for", async () => {
    const clock = installClock({ date: "2030-01-02T03:04:05.000Z" });
    const started = performance.now();
    expect(new Date().toISOString()).toBe("2030-01-02T03:04:05.000Z");
    await clock.advance(1500);
    expect(Date.now()).toBe(new realDate("2030-01-02T03:04:06.500Z").getTime());
    expect(performance.now() - started).toBe(1500);
    expect(new Date(0).getTime()).toBe(0);
    expect(new Date() instanceof Date).toBe(true);
  });

  test("a debounce waits for quiet: nothing until its delay after the last call; runAll empties the queue", async () => {
    const clock = installClock();
    const calls: string[] = [];
    let timer: ReturnType<typeof setTimeout> | undefined;
    const debounced = (value: string) => {
      clearTimeout(timer);
      timer = setTimeout(() => calls.push(value), 300);
    };
    debounced("a");
    await clock.advance(200);
    debounced("ab");
    await clock.advance(299);
    expect(calls).toEqual([]);
    await clock.advance(1);
    expect(calls).toEqual(["ab"]);
    debounced("abc");
    setTimeout(() => setTimeout(() => calls.push("chained"), 1000), 1000);
    await clock.runAll();
    expect(calls).toEqual(["ab", "abc", "chained"]);
    expect(clock.elapsed).toBe(2500);
  });

  test("runAll stops at an endless interval with an error instead of hanging", async () => {
    const clock = installClock();
    setInterval(() => {}, 10);
    await expect(clock.runAll({ limit: 50 })).rejects.toThrow(/fired 50 timers and more are due/);
  });

  test("cleanup puts the real timers and Date back", async () => {
    installClock();
    expect(setTimeout).not.toBe(realSetTimeout);
    cleanup();
    expect(setTimeout).toBe(realSetTimeout);
    expect(Date).toBe(realDate);
    expect(() => installClock().uninstall()).not.toThrow();
  });
});

describe("a render on the fake clock", () => {
  test("a transition steps as the clock advances, with no real waiting", async () => {
    const clock = installClock();
    let items = ["b"];
    const view = await render(() => (
      <Column gap={10}>
        {items.map((id) => (
          <Pressable key={id} id={id} layout style={{ width: 100, height: 40, transition: { layout: { duration: 100, easing: "linear" } } }} />
        ))}
      </Column>
    ), { width: 320, height: 240 });
    const before = (await view.box("b"))!;
    items = ["a", "b"];
    await view.rerender();
    expect((await view.box("b"))!.animatedBox).toEqual({ x: before.x, y: before.y, width: 100, height: 40 });
    await clock.advance(50);
    expect((await view.box("b"))!.animatedBox!.y).toBe(before.y + 25);
    await view.advance(50);
    expect((await view.box("b"))!.animatedBox).toBeUndefined();
    expect(clock.elapsed).toBe(100);
  });

  test("a spring runs until it comes to rest, past its duration, and then ends", async () => {
    const clock = installClock();
    let opacity = 1;
    const ended: string[] = [];
    const view = await render(() => (
      <View id="box" onTransitionEnd={(event) => ended.push(event.property)}
        style={{ width: 40, height: 40, background: "#ff0000", opacity, transition: { opacity: { duration: 200, easing: { type: "spring", bounce: 0.3 } } } }} />
    ));
    opacity = 0;
    await view.rerender();
    await clock.advance(100);
    expect(ended).toEqual([]);
    await clock.runAll();
    expect(ended).toEqual(["opacity"]);
    expect(clock.elapsed).toBeGreaterThan(200);
  });

  test("keyframe animations loop on the clock: runAll gives up on an infinite one", async () => {
    const clock = installClock();
    const view = await render(<View id="pulse" style={{ width: 20, height: 20, background: "#000", animation: { from: { opacity: 0 }, duration: 100, iterations: "infinite" } }} />);
    const at = () => view.pixels().rgba[(10 * view.pixels().width + 10) * 4]!;
    const first = at();
    await clock.advance(50);
    expect(at()).not.toBe(first);
    await expect(clock.runAll({ limit: 100 })).rejects.toThrow(/fired 100 timers/);
  });

  test("requestAnimationFrame callbacks run on runToFrame, with the frame's time", async () => {
    const clock = installClock();
    const view = await render(<Text>frames</Text>);
    const times: number[] = [];
    const loop = (time: number) => {
      times.push(time);
      if (times.length < 3) view.app.requestAnimationFrame(loop);
    };
    view.app.requestAnimationFrame(loop);
    await clock.runToFrame();
    expect(times).toEqual([performance.now()]);
    expect(times[0]! % 16).toBe(0);
    await clock.runToFrame();
    await clock.runToFrame();
    expect(times.map((time) => time - times[0]!)).toEqual([0, 16, 32]);
    await clock.runToFrame();
    expect(times).toHaveLength(3);
  });

  test("uninstalled mid-test, the clock hands a render's pending frame to the real timers", async () => {
    const clock = installClock();
    const view = await render(<Text>frames</Text>);
    const frame = new Promise<number>((resolve) => view.app.requestAnimationFrame(resolve));
    await view.settle();
    clock.uninstall();
    expect(typeof (await frame)).toBe("number");
  }, 2000);

  test("installed and uninstalled within a frame a render made before asked for, the clock leaves it one frame loop, which stops", async () => {
    const view = await render(<Text>frames</Text>);
    const frames: number[] = [];
    view.app.onEvent((event) => {
      if (event.type === "frame") frames.push(event.frames);
    });
    const frame = new Promise<unknown>((resolve) => view.app.requestAnimationFrame(resolve));
    installClock().uninstall();
    await frame;
    // Another render's frames, on the same grid: a second loop would have emitted one by its third.
    const other = await render(<Text>other</Text>);
    await new Promise<void>((resolve) => {
      let count = 0;
      const loop = () => (++count < 3 ? other.app.requestAnimationFrame(loop) : resolve());
      other.app.requestAnimationFrame(loop);
    });
    expect(frames).toEqual([1]);
  }, 2000);

  test("with a render open, a hundred frames step in milliseconds: the render settles without a real timer's wait", async () => {
    const realNow = performance.now.bind(performance);
    const clock = installClock();
    await render(<Text>frames</Text>);
    const start = realNow();
    for (let frame = 0; frame < 100; frame++) await clock.runToFrame();
    expect(realNow() - start).toBeLessThan(250);
  });

  test("a search field's debounce runs on the clock as the user types", async () => {
    const clock = installClock();
    const searches: string[] = [];
    let timer: ReturnType<typeof setTimeout> | undefined;
    const view = await render(() => (
      <Input id="q" onChange={(value) => {
        clearTimeout(timer);
        timer = setTimeout(() => searches.push(value), 250);
      }} />
    ));
    await fireEvent.type(view.getByTestId("q"), "ta");
    await clock.advance(100);
    await fireEvent.type(view.getByTestId("q"), "rve");
    await clock.advance(249);
    expect(searches).toEqual([]);
    await clock.advance(1);
    expect(searches).toEqual(["tarve"]);
  });
});
