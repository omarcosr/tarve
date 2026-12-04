import { Button, Column, Row, Text, View, Window, batch, signal, type Signal, type SizeEvent } from "@tarve/core";

/** `left` and `top` are bound to the ball's view: setting them moves it without a render. */
export interface Ball { x: number; y: number; vx: number; vy: number; size: number; color: string; left: Signal<number>; top: Signal<number> }

const colors = ["#f05289", "#14d39a", "#0f8fb8", "#9b5de5", "#fdcb5c", "#ef4766"];
const steps = [-100, -10, 10, 100] as const;
const target = 60;
const bars = 40;

export const state = {
  balls: [] as Ball[],
  width: 480,
  height: 780,
  fps: 0,
  /** Position updates JS delivered per second: the rate the balls really move at. */
  ups: 0,
  history: [] as number[],
};

const meter = {
  fps: signal("0"),
  fpsTone: signal(fpsColor(0)),
  ups: signal("js 0/s"),
  upsTone: signal(fpsColor(0)),
  bars: Array.from({ length: bars }, () => ({ height: signal(2), tone: signal("#262c3b") })),
};

/** Shows the latest reading in the meter through its signals: the tree does not render again. */
export function showReading(): void {
  const values = state.history.slice(-bars);
  batch(() => {
    meter.fps.value = state.fps.toFixed(0);
    meter.fpsTone.value = fpsColor(state.fps);
    meter.ups.value = `js ${state.ups}/s`;
    meter.upsTone.value = fpsColor(state.ups);
    meter.bars.forEach((bar, index) => {
      const value = values[values.length - bars + index];
      bar.height.value = value === undefined ? 2 : Math.max(3, Math.min(1, value / target) * 18);
      bar.tone.value = value === undefined ? "#262c3b" : fpsColor(value);
    });
  });
}

function makeBall(): Ball {
  const size = 24 + Math.random() * 44;
  const angle = Math.random() * Math.PI * 2;
  const speed = 80 + Math.random() * 160;
  const x = Math.random() * Math.max(0, state.width - size);
  const y = Math.random() * Math.max(0, state.height - size);
  return {
    x, y,
    vx: Math.cos(angle) * speed,
    vy: Math.sin(angle) * speed,
    size,
    color: colors[Math.floor(Math.random() * colors.length)]!,
    left: signal(x),
    top: signal(y),
  };
}

export function setCount(count: number): void {
  const next = Math.max(0, count);
  while (state.balls.length < next) state.balls.push(makeBall());
  state.balls.length = next;
}

export function step(seconds: number): void {
  const { width, height } = state;
  batch(() => {
    for (const ball of state.balls) {
      ball.x += ball.vx * seconds;
      ball.y += ball.vy * seconds;
      if (ball.x < 0) { ball.x = 0; ball.vx = Math.abs(ball.vx); }
      else if (ball.x + ball.size > width) { ball.x = Math.max(0, width - ball.size); ball.vx = -Math.abs(ball.vx); }
      if (ball.y < 0) { ball.y = 0; ball.vy = Math.abs(ball.vy); }
      else if (ball.y + ball.size > height) { ball.y = Math.max(0, height - ball.size); ball.vy = -Math.abs(ball.vy); }
      ball.left.value = ball.x;
      ball.top.value = ball.y;
    }
  });
}

function fpsColor(fps: number): string {
  return fps >= target * 0.9 ? "#86efac" : fps >= target * 0.5 ? "#fbbf24" : "#f87171";
}

function Meter() {
  return (
    <Column gap={10} style={{ position: "absolute", left: 12, top: 12, width: 200, padding: 12, radius: 10, background: "#11151dd9" }}>
      <Row align="end" gap={8}>
        <Text id="fps-value" size={28} style={{ foreground: meter.fpsTone, lineHeight: 1, fontFamily: "monospace" }}>{meter.fps}</Text>
        <Text size={13} color="#8b93a7">fps</Text>
        <Text id="ups-value" size={13} style={{ foreground: meter.upsTone, fontFamily: "monospace" }}>{meter.ups}</Text>
      </Row>
      <Row id="fps-graph" align="end" gap={1} style={{ height: 18 }}>
        {meter.bars.map((bar, index) => <View key={index} style={{ flex: 1, height: bar.height, background: bar.tone }} />)}
      </Row>
    </Column>
  );
}

function Stage() {
  return (
    <View id="stage" flex={1} style={{ overflow: "hidden", minHeight: 0 }}
      onSize={(size: SizeEvent) => { state.width = size.width; state.height = size.height; }}>
      {state.balls.map((ball, index) => (
        <View key={index} style={{ position: "absolute", left: ball.left, top: ball.top, width: ball.size, height: ball.size,
          radius: ball.size / 2, background: ball.color }} />
      ))}
      <Meter />
    </View>
  );
}

function Controls() {
  const button = (delta: number) => (
    <Button key={delta} id={`count${delta > 0 ? "+" : ""}${delta}`} variant="secondary" style={{ width: 72 }}
      onClick={() => setCount(state.balls.length + delta)}>{delta > 0 ? `+${delta}` : `−${-delta}`}</Button>
  );
  return (
    <Row align="center" justify="center" gap={10} style={{ height: 72, shrink: 0, background: "#11141a" }}>
      {button(steps[0])}
      {button(steps[1])}
      <Text id="count" size={20} style={{ width: 72, textAlign: "center", fontFamily: "monospace" }}>{String(state.balls.length)}</Text>
      {button(steps[2])}
      {button(steps[3])}
    </Row>
  );
}

export function BounceView() {
  return (
    <Window title={`Bounce — ${state.balls.length} balls`} width={480} height={860} minWidth={420} minHeight={400}
      position="center" style={{ background: "#0a0b0f", foreground: "#e5e7eb" }}>
      <Column flex={1} style={{ minHeight: 0 }}>
        <Stage />
        <Controls />
      </Column>
    </Window>
  );
}
