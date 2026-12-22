import { describe, expect, test } from "bun:test";
import type { LottieInfo } from "./native";
import { LottiePlayer, type FrameClock, type PlayerOptions } from "./player";

/** A clock the test moves: `advance(ms)` runs the callback waiting each time it comes due on the way. */
class Clock implements FrameClock {
  time = 1000;
  /** When the callback waiting is due, and how long after it was asked for. */
  waiting: { at: number; delay: number; callback: (time: number) => void } | undefined;
  /** Callbacks run. */
  calls = 0;
  now(): number {
    return this.time;
  }
  request(delay: number, callback: (time: number) => void): void {
    this.waiting = { at: this.time + delay, delay, callback };
  }
  cancel(): void {
    this.waiting = undefined;
  }
  get pending(): boolean {
    return this.waiting !== undefined;
  }
  advance(ms = 0): void {
    const end = this.time + ms;
    while (this.waiting && this.waiting.at <= end) {
      const { at, callback } = this.waiting;
      this.waiting = undefined;
      this.time = Math.max(this.time, at);
      this.calls++;
      callback(this.time);
    }
    this.time = end;
  }
  /** Time passes with no callback run (the window hidden): the one waiting runs late after. */
  skip(ms: number): void {
    this.time += ms;
  }
}

// 60 frames at 30 fps: 2 s a play.
const INFO: LottieInfo = {
  first: 0, end: 60, fps: 30, width: 100, height: 100,
  markers: [{ name: "intro", start: 0, duration: 30 }, { name: "outro", start: 30, duration: 30 }, { name: "pose", start: 12, duration: 0 }],
  animations: [], animation: null, slots: [], warnings: [],
};

function setup(options: PlayerOptions = {}) {
  const clock = new Clock();
  const drawn: number[] = [];
  const loops: number[] = [];
  let completed = 0;
  const player = new LottiePlayer(INFO, clock, {
    draw: frame => drawn.push(frame),
    loop: count => loops.push(count),
    complete: () => completed++,
  }, options);
  player.setActive(true);
  return { clock, player, drawn, loops, completed: () => completed };
}

describe("LottiePlayer", () => {
  test("plays at the animation's frame rate, called back only when the frame shown changes", () => {
    const { clock, player, drawn } = setup();
    clock.advance();
    expect(drawn).toEqual([0]);
    expect(clock.pending).toBe(false);
    player.play();
    // Frame 1 is a thirtieth of a second away: no callback before.
    expect(clock.waiting!.delay).toBeCloseTo(1000 / 30, 2);
    // Callbacks come a microsecond after each frame's time at most: half a millisecond more reaches frame 30.
    clock.advance(1000.5);
    // A second at 30 fps: frames 1 to 30, one callback each.
    expect(drawn).toEqual(Array.from({ length: 31 }, (_, frame) => frame));
    expect(clock.calls).toBe(31);
    expect(player.frame).toBeCloseTo(30, 3);
    expect(player.playing).toBe(true);
  });

  test("asks for no callback while paused, hidden or done, and one for a seek while paused", () => {
    const { clock, player, drawn } = setup();
    clock.advance();
    player.play();
    expect(clock.pending).toBe(true);
    player.pause();
    expect(clock.pending).toBe(false);
    player.seek(45);
    expect(clock.waiting!.delay).toBe(0);
    clock.advance(500);
    expect(drawn.at(-1)).toBe(45);
    expect(clock.pending).toBe(false);
    player.play();
    player.setActive(false);
    expect(clock.pending).toBe(false);
    clock.advance(5000);
    player.setActive(true);
    // Shown again, it goes on from where it was, not from the time it was hidden.
    clock.advance(100.5);
    expect(player.frame).toBeCloseTo(48, 3);
  });

  test("a loop count repeats, then completes on the last frame with no more callbacks asked for", () => {
    const { clock, player, drawn, loops, completed } = setup({ loop: 2 });
    player.play();
    clock.advance(6000.5);
    expect(loops).toEqual([1, 2]);
    expect(completed()).toBe(1);
    expect(player.frame).toBe(59);
    expect(drawn.at(-1)).toBe(59);
    expect(player.playing).toBe(false);
    expect(clock.pending).toBe(false);
    // Play again: from the start, loops counted anew.
    player.play();
    clock.advance();
    expect(drawn.at(-1)).toBe(0);
    expect(player.loops).toBe(0);
  });

  test("loop true wraps the frame; a callback held back counts every loop it passed in one event", () => {
    const { clock, player, loops, completed } = setup({ loop: true });
    player.play();
    clock.advance(2100.5);
    expect(loops).toEqual([1]);
    expect(player.frame).toBeCloseTo(3, 3);
    // The window hidden: the callback waiting comes ten seconds late.
    clock.skip(10_000);
    clock.advance();
    expect(loops).toEqual([1, 6]);
    expect(player.frame).toBeCloseTo(3, 1);
    expect(completed()).toBe(0);
  });

  test("speed scales the rate and times the callback waiting anew; direction -1 shows each frame back to the first", () => {
    const fast = setup({ speed: 2 });
    fast.clock.advance();
    fast.player.play();
    expect(fast.clock.waiting!.delay).toBeCloseTo(1000 / 60, 2);
    fast.clock.advance(100.5);
    expect(fast.player.frame).toBeCloseTo(6, 3);
    fast.player.setSpeed(0.5);
    expect(fast.clock.waiting!.delay).toBe(0);
    fast.clock.advance();
    // Frame 7 at 15 frames a second from where it is.
    expect(fast.clock.waiting!.delay).toBeCloseTo(((7 - fast.player.frame) / 15) * 1000, 2);

    const back = setup({ direction: -1 });
    back.clock.advance();
    expect(back.drawn).toEqual([59]);
    back.player.play();
    back.clock.advance(100.5);
    // Each frame for a thirtieth of a second, the last one too.
    expect(back.drawn).toEqual([59, 58, 57, 56]);
    back.clock.advance(900);
    expect(back.player.frame).toBeCloseTo(29, 3);
    back.clock.advance(1000);
    expect(back.completed()).toBe(1);
    expect(back.player.frame).toBe(0);
    expect(back.drawn.at(-1)).toBe(0);
  });

  test("reversed between the segment's last frame and its end, or forward again before its start, each callback draws the next frame", () => {
    const back = setup();
    back.player.play();
    back.player.seek(58);
    back.clock.advance();
    // The callback for frame 59 comes half a frame late: frame 59.5, which still shows 59.
    back.clock.skip(50);
    back.clock.advance();
    expect(back.drawn.at(-1)).toBe(59);
    back.player.setDirection(-1);
    back.clock.advance();
    const backCalls = back.clock.calls;
    back.clock.advance(2100);
    // One callback per frame drawn, 58 down to 0, and the one that completes on frame 0.
    expect(back.drawn.slice(back.drawn.indexOf(59) + 1)).toEqual(Array.from({ length: 59 }, (_, index) => 58 - index));
    expect(back.clock.calls - backCalls).toBe(60);
    expect(back.completed()).toBe(1);
    expect(back.player.frame).toBe(0);

    const forward = setup({ direction: -1 });
    forward.player.play();
    forward.player.seek(1);
    forward.clock.advance();
    // Frame -0.5, which still shows 0.
    forward.clock.skip(50);
    forward.clock.advance();
    expect(forward.drawn.at(-1)).toBe(0);
    forward.player.setDirection(1);
    forward.clock.advance();
    const forwardCalls = forward.clock.calls;
    forward.clock.advance(2100);
    expect(forward.drawn.slice(forward.drawn.lastIndexOf(0) + 1)).toEqual(Array.from({ length: 59 }, (_, index) => index + 1));
    expect(forward.clock.calls - forwardCalls).toBe(60);
    expect(forward.completed()).toBe(1);
    expect(forward.player.frame).toBe(59);
  });

  test("a seek or a speed change while playing goes on from where playback was at that moment", () => {
    const { clock, player } = setup();
    player.play();
    player.seek(58);
    clock.advance();
    clock.skip(50);
    clock.advance();
    player.setDirection(-1);
    clock.advance();
    // Frame 59.5 backwards: 59 shows until frame 58, 50 ms away, with no callback before.
    clock.skip(40);
    player.seek(30);
    clock.advance();
    expect(player.frame).toBe(30);
    clock.skip(20);
    player.setSpeed(2);
    clock.advance();
    // 20 ms at 30 frames a second, back from 30.
    expect(player.frame).toBeCloseTo(29.4, 6);
  });

  test("a seek while the callback is late keeps the loops played before it", () => {
    const { clock, player, loops, completed } = setup({ loop: 2 });
    player.play();
    clock.advance(100);
    // The window covered: 4.6 s pass with no callback, past the end twice.
    clock.skip(4500);
    player.seek(10);
    clock.advance(1600);
    expect(loops).toEqual([2]);
    expect(completed()).toBe(0);
    // The last play, from frame 10: 50 frames.
    clock.advance(100);
    expect(completed()).toBe(1);
    expect(player.frame).toBe(59);
  });

  test("a segment by frames or by marker bounds playback, progress and seeking", () => {
    const { clock, player, drawn, completed } = setup({ segment: "outro" });
    clock.advance();
    expect(drawn).toEqual([30]);
    expect(player.segment).toEqual([30, 60]);
    player.seekProgress(0.5);
    expect(player.frame).toBeCloseTo(44.5, 6);
    player.seek(10);
    expect(player.frame).toBe(30);
    // The frame (30) is past the new segment: it moves to its start.
    player.setSegment([10, 20]);
    expect(player.frame).toBe(10);
    player.play();
    clock.advance(1000);
    expect(completed()).toBe(1);
    expect(player.frame).toBe(19);
    expect(player.progress).toBe(1);
    expect(() => player.setSegment("missing")).toThrow(/no marker "missing" \(the animation has "intro", "outro", "pose"\)/);
    expect(() => player.setSegment("pose")).toThrow(/is a moment/);
    expect(() => player.setSegment([70, 80])).toThrow(/holds no frame/);
  });

  test("reduced motion holds the chosen frame without asking for callbacks, and playback resumes from it after", () => {
    const { clock, player, drawn } = setup({ loop: true, reducedMotionFrame: "pose" });
    player.setReducedMotion(true);
    player.play();
    expect(player.playing).toBe(false);
    clock.advance(1000);
    expect(drawn).toEqual([12]);
    expect(clock.pending).toBe(false);
    player.setReducedMotion(false);
    expect(player.playing).toBe(true);
    clock.advance(100.5);
    expect(drawn).toEqual([12, 13, 14, 15]);
  });

  test("stop shows the start; dispose cancels the callback asked for", () => {
    const { clock, player, drawn } = setup();
    player.play();
    clock.advance(500.5);
    player.stop();
    clock.advance(100);
    expect(drawn.at(-2)).toBe(15);
    expect(drawn.at(-1)).toBe(0);
    expect(player.playing).toBe(false);
    player.play();
    expect(clock.pending).toBe(true);
    player.dispose();
    expect(clock.pending).toBe(false);
  });

  test("rejects a speed, direction or loop it cannot play", () => {
    expect(() => setup({ speed: 0 })).toThrow(/speed must be a positive number/);
    expect(() => setup({ speed: -1 })).toThrow(/reverse with direction -1/);
    expect(() => setup({ direction: 2 as 1 })).toThrow(/direction is 1 or -1/);
    expect(() => setup({ loop: 1.5 })).toThrow(/loop is a boolean or a count/);
  });
});
