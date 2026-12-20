// The 5 s title card example/intro.tsx renders (and scripts/bench.tsx times): a video program. What
// moves: keyframe animations (the title sliding in, the card fading and growing), a spinner, a
// progress bar and a time badge that read the render clock, bars set by requestAnimationFrame
// callbacks from the frame's time, and a badge a 3 s setTimeout shows: each on its exact frame.
import { defineVideo, type VideoClock } from "../src/index";
import { Badge, Column, Progress, Row, Spinner, Text, View, Window, darkTheme, signal, type AppHandle } from "@tarve/core";

/** Bar heights a requestAnimationFrame loop sets each frame from the frame's time (`animate`). */
const heights = Array.from({ length: 24 }, () => signal(12));
const done = signal(false);

/** `onStart`: the requestAnimationFrame loop behind the bars, and the timer of the done badge. */
export function animate(app: AppHandle): void {
  const frame = (time: number) => {
    heights.forEach((height, index) => { height.value = 12 + 52 * (0.5 + 0.5 * Math.sin(time / 260 + index * 0.45)); });
    app.requestAnimationFrame(frame);
  };
  app.requestAnimationFrame(frame);
  setTimeout(() => { done.value = true; }, 3000);
}

function Chart() {
  return (
    <Row gap={6} align="end" style={{ height: 64 }}>
      {heights.map((height, index) => <View key={index} style={{ width: 10, height, radius: 3, background: index % 2 ? "#38bdf8" : "#818cf8" }} />)}
    </Row>
  );
}

/** Reads the clock (`clock.frame`, `clock.time`): renders again each frame. */
export function Intro(clock: VideoClock) {
  return (
    <Window width={1280} height={720} theme={darkTheme} style={{ background: "linear-gradient(135deg, #0f172a, #1e1b4b 60%, #312e81)" }}>
      <Column flex={1} align="center" justify="center" gap={28}>
        <Text size={64} weight={700} style={{ foreground: "#f8fafc", animation: { from: { opacity: 0, transform: "translateY(40px)" }, duration: 900, easing: "easeOut" } }}>
          Tarve, frame by frame
        </Text>
        <Column gap={18} padding={28} style={{
          width: 640, radius: 20, background: "#0b1220", boxShadow: "0 18px 48px rgba(0,0,0,0.45)",
          animation: { from: { opacity: 0, transform: "scale(0.92)" }, delay: 400, duration: 700, easing: "easeOut" },
        }}>
          <Row gap={12} align="center">
            <Spinner size={22} />
            <Text size={20} style={{ foreground: "#cbd5e1" }}>Rendering offscreen on a stepped clock</Text>
            <View flex={1} />
            <Badge>{clock.time.toFixed(2)} s</Badge>
            {done.value ? <Badge>3 s timer done</Badge> : null}
          </Row>
          <Chart />
          <Progress value={clock.frame / (clock.frames - 1) * 100} label="Progress" />
        </Column>
      </Column>
    </Window>
  );
}

export default defineVideo({ view: Intro, onStart: animate });
