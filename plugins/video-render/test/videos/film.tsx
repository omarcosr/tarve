// The test film (test/scenarios.tsx): white bars on black, each as wide as its clock reader says,
// on frames that each keep the thread busy for 40 ms, longer than a frame lasts at 30 fps.
import { busy } from "./real-time";
import { defineVideo, type VideoClock } from "../../src/index";
import { View, Window, store, type AppHandle } from "@tarve/core";

export const WIDTH = 256, HEIGHT = 112, FPS = 30, FRAMES = 31;
/** Pixels a frame: a bar that follows the clock is STEP × frame wide, FULL after 1 s. */
export const STEP = 4;
export const FULL = STEP * (FRAMES - 1);
const SPAN_MS = 1000;
/** ms a frame's view keeps the thread busy. */
const LOAD_MS = 40;
/** Rows of the bars (top, height), by what sets their width. */
export const BARS = {
  keyframes: [4, 8], transition: [16, 8], animationFrame: [28, 8], clock: [40, 8],
  dateNow: [52, 8], newDate: [64, 8], performanceNow: [76, 8], timeout: [88, 8], interval: [100, 8],
} as const;
export type Bar = keyof typeof BARS;
/** The bars no process clock moves: a capture outside a render process draws them the same. */
export const STEPPED_BARS: readonly Bar[] = ["keyframes", "transition", "animationFrame", "clock"];
/** Date.now() at a video's first frame unless the render says. */
const FIRST_DATE = Date.UTC(2000, 0, 1);
const PER_MS = FULL / SPAN_MS;

const bar = (name: Bar, style: Record<string, unknown>) =>
  <View key={name} style={{ position: "absolute", left: 0, top: BARS[name][0], height: BARS[name][1], background: "#ffffff", ...style }} />;

/**
 * The bars a stepped clock moves: a keyframe animation, a transition started before the first
 * frame, a requestAnimationFrame loop (its time) and a view that reads the render clock.
 */
export function steppedBars() {
  const state = store({ wide: false });
  const animationFrame = store({ width: 0 });
  const bars = (clock: Pick<VideoClock, "frame">) => [
    bar("keyframes", { width: FULL, animation: { from: { width: 0 }, to: { width: FULL }, duration: SPAN_MS, easing: "linear" } }),
    bar("transition", { width: state.wide ? FULL : 0, transition: { width: { duration: SPAN_MS, easing: "linear" } } }),
    bar("animationFrame", { width: animationFrame.width }),
    bar("clock", { width: clock.frame * STEP }),
  ];
  const start = (app: AppHandle) => {
    state.wide = true;
    const frame = (time: number) => {
      animationFrame.width = time * PER_MS;
      app.requestAnimationFrame(frame);
    };
    app.requestAnimationFrame(frame);
  };
  return { bars, start };
}

const stepped = steppedBars();
const timers = store({ fired: false, ticks: 0 });

/**
 * Then the process's clocks: Date.now(), new Date() and performance.now(), a setTimeout of 500 ms
 * (frame 15) that fills its bar, and a setInterval of 100 ms that widens its own.
 */
export default defineVideo({
  view: (clock) => {
    busy(LOAD_MS);
    return (
      <Window width={WIDTH} height={HEIGHT} style={{ background: "#000000" }}>
        {stepped.bars(clock)}
        {bar("dateNow", { width: (Date.now() - FIRST_DATE) * PER_MS })}
        {bar("newDate", { width: (new Date().getTime() - FIRST_DATE) * PER_MS })}
        {bar("performanceNow", { width: performance.now() * PER_MS })}
        {bar("timeout", { width: timers.fired ? FULL : 0 })}
        {bar("interval", { width: timers.ticks * 100 * PER_MS })}
      </Window>
    );
  },
  onStart(app) {
    stepped.start(app);
    setTimeout(() => { timers.fired = true; }, 500);
    setInterval(() => { timers.ticks++; }, 100);
  },
});
