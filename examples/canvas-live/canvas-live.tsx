// A live dashboard on Canvas 2D: both canvases are drawn through app.canvas(id).getContext("2d")
// inside app.requestAnimationFrame, so each frame sends one list of calls per canvas, drawn once
// on its bitmap, and the JSX tree never renders again. Paused, nothing draws and no frames are
// asked for. As on the web, each bitmap is its CSS size times the device pixel ratio, drawn
// under a scale of that ratio, so it stays sharp on a high-DPI screen.
// Start count: `bun canvas-live/canvas-live.tsx 5000`.
import { Button, Column, Row, Text, View, Window, batch, createApp, signal, type CanvasRenderingContext2D } from "@tarve/core";

const CHART_W = 760, CHART_H = 280;
const FIELD_W = 760, FIELD_H = 300;
const PLOT = { left: 44, right: CHART_W - 14, top: 34, bottom: CHART_H - 26 };
const SAMPLES = 180;
const SAMPLE_RATE = 30;
const STEP = 500;
const MAX_PARTICLES = 20_000;
const series = [
  { name: "requests", color: "#38bdf8", base: 62, swing: 18, value: 60 },
  { name: "latency", color: "#f472b6", base: 38, swing: 12, value: 40 },
  { name: "errors", color: "#fbbf24", base: 14, swing: 8, value: 12 },
  { name: "cache", color: "#4ade80", base: 80, swing: 6, value: 82 },
].map(item => ({ ...item, data: new Float32Array(SAMPLES).fill(item.value) }));
const hues = Array.from({ length: 16 }, (_, index) => `hsl(${190 + index * 9}, 85%, ${55 + (index % 4) * 6}%)`);

const state = {
  running: true,
  /** Device pixels per CSS px of the window: each bitmap pixel is one of them. */
  dpr: 1,
  /** Seconds of stream time, and the part of a sample interval since the last one was added. */
  time: 0,
  pending: 0,
  chartPointer: undefined as { x: number; y: number } | undefined,
  fieldPointer: undefined as { x: number; y: number } | undefined,
  count: 0,
  x: new Float32Array(MAX_PARTICLES),
  y: new Float32Array(MAX_PARTICLES),
  vx: new Float32Array(MAX_PARTICLES),
  vy: new Float32Array(MAX_PARTICLES),
  drawMs: [] as number[],
};

const readout = {
  fps: signal("–"),
  draw: signal("js –"),
  phases: signal("native –"),
  count: signal("0"),
};

function setCount(count: number): void {
  const next = Math.max(0, Math.min(MAX_PARTICLES, count));
  for (let i = state.count; i < next; i++) {
    state.x[i] = Math.random() * FIELD_W;
    state.y[i] = Math.random() * FIELD_H;
    state.vx[i] = 0;
    state.vy[i] = 0;
  }
  state.count = next;
  readout.count.value = String(next);
}

function addSample(): void {
  const t = state.time;
  for (const [index, item] of series.entries()) {
    const wave = Math.sin(t * (0.7 + index * 0.3)) * 0.6 + Math.sin(t * (2.3 + index)) * 0.4;
    item.value += (item.base + wave * item.swing - item.value) * 0.15 + (Math.random() - 0.5) * item.swing * 0.35;
    item.value = Math.max(2, Math.min(98, item.value));
    item.data.copyWithin(0, 1);
    item.data[SAMPLES - 1] = item.value;
  }
}

function advance(seconds: number): void {
  state.time += seconds;
  state.pending += seconds * SAMPLE_RATE;
  while (state.pending >= 1) {
    addSample();
    state.pending -= 1;
  }
  const { x, y, vx, vy } = state;
  const pointer = state.fieldPointer;
  const t = state.time;
  for (let i = 0; i < state.count; i++) {
    const angle = Math.sin(x[i]! * 0.009 + t * 0.6) * Math.cos(y[i]! * 0.011 - t * 0.4) * Math.PI * 2;
    let ax = Math.cos(angle) * 90 - vx[i]!, ay = Math.sin(angle) * 90 - vy[i]!;
    if (pointer) {
      const dx = x[i]! - pointer.x, dy = y[i]! - pointer.y;
      const d2 = dx * dx + dy * dy + 1;
      if (d2 < 90 * 90) {
        const push = 4_000_000 / d2;
        ax += dx / Math.sqrt(d2) * Math.min(push, 2400);
        ay += dy / Math.sqrt(d2) * Math.min(push, 2400);
      }
    }
    vx[i] = vx[i]! + ax * seconds * 3;
    vy[i] = vy[i]! + ay * seconds * 3;
    x[i] = (x[i]! + vx[i]! * seconds + FIELD_W) % FIELD_W;
    y[i] = (y[i]! + vy[i]! * seconds + FIELD_H) % FIELD_H;
    // The flow gathers particles onto a few streams: some respawn anywhere each second.
    if (Math.random() < seconds * 0.3) {
      x[i] = Math.random() * FIELD_W;
      y[i] = Math.random() * FIELD_H;
    }
  }
}

const plotX = (position: number) => PLOT.left + (position / (SAMPLES - 1)) * (PLOT.right - PLOT.left);
const plotY = (value: number) => PLOT.bottom - (value / 100) * (PLOT.bottom - PLOT.top);

/** The series' line from the plot's left edge, scrolled by the part of a sample already elapsed. */
function tracePath(ctx: CanvasRenderingContext2D, data: Float32Array): void {
  const shift = state.pending;
  const first = data[0]! + (data[1]! - data[0]!) * shift;
  ctx.moveTo(PLOT.left, plotY(first));
  for (let i = 1; i < SAMPLES; i++) ctx.lineTo(plotX(i - shift), plotY(data[i]!));
}

function drawChart(ctx: CanvasRenderingContext2D): void {
  ctx.setTransform(state.dpr, 0, 0, state.dpr, 0, 0);
  ctx.clearRect(0, 0, CHART_W, CHART_H);
  ctx.fillStyle = "#0f131c";
  ctx.beginPath();
  ctx.roundRect(0, 0, CHART_W, CHART_H, 10);
  ctx.fill();

  ctx.font = "11px sans-serif";
  ctx.lineWidth = 1;
  ctx.strokeStyle = "#1f2633";
  ctx.fillStyle = "#6b7385";
  ctx.textAlign = "right";
  ctx.textBaseline = "middle";
  for (let value = 0; value <= 100; value += 25) {
    const y = Math.round(plotY(value)) + 0.5;
    ctx.beginPath();
    ctx.moveTo(PLOT.left, y);
    ctx.lineTo(PLOT.right, y);
    ctx.stroke();
    ctx.fillText(String(value), PLOT.left - 8, y);
  }
  ctx.textAlign = "center";
  ctx.textBaseline = "top";
  const secondsShown = (SAMPLES - 1) / SAMPLE_RATE;
  for (let seconds = 0; seconds <= secondsShown; seconds += 1) {
    const x = plotX(SAMPLES - 1 - seconds * SAMPLE_RATE);
    ctx.fillText(seconds === 0 ? "now" : `−${seconds}s`, x, PLOT.bottom + 8);
  }

  const lead = series[0]!;
  const fill = ctx.createLinearGradient(0, PLOT.top, 0, PLOT.bottom);
  fill.addColorStop(0, "rgba(56, 189, 248, 0.38)");
  fill.addColorStop(1, "rgba(56, 189, 248, 0)");
  ctx.beginPath();
  tracePath(ctx, lead.data);
  ctx.lineTo(PLOT.right, PLOT.bottom);
  ctx.lineTo(PLOT.left, PLOT.bottom);
  ctx.closePath();
  ctx.fillStyle = fill;
  ctx.fill();

  ctx.lineWidth = 2;
  ctx.lineJoin = "round";
  for (const item of series) {
    ctx.beginPath();
    tracePath(ctx, item.data);
    ctx.strokeStyle = item.color;
    ctx.stroke();
  }

  ctx.textAlign = "left";
  ctx.textBaseline = "middle";
  ctx.font = "12px sans-serif";
  let legend = PLOT.left;
  for (const item of series) {
    ctx.fillStyle = item.color;
    ctx.beginPath();
    ctx.arc(legend + 4, 16, 4, 0, Math.PI * 2);
    ctx.fill();
    ctx.fillStyle = "#c7cdd9";
    ctx.fillText(item.name, legend + 13, 16);
    legend += 13 + ctx.measureText(item.name).width + 18;
  }

  const pointer = state.chartPointer;
  if (pointer && pointer.x >= PLOT.left && pointer.x <= PLOT.right && pointer.y >= PLOT.top && pointer.y <= PLOT.bottom) drawTooltip(ctx, pointer);
}

function drawTooltip(ctx: CanvasRenderingContext2D, pointer: { x: number; y: number }): void {
  const position = (pointer.x - PLOT.left) / (PLOT.right - PLOT.left) * (SAMPLES - 1) + state.pending;
  const index = Math.max(0, Math.min(SAMPLES - 1, Math.round(position)));
  const x = plotX(index - state.pending);
  ctx.save();
  ctx.setLineDash([4, 4]);
  ctx.lineWidth = 1;
  ctx.strokeStyle = "#8b93a7";
  ctx.beginPath();
  ctx.moveTo(x, PLOT.top);
  ctx.lineTo(x, PLOT.bottom);
  ctx.stroke();
  ctx.restore();
  for (const item of series) {
    ctx.beginPath();
    ctx.arc(x, plotY(item.data[index]!), 4, 0, Math.PI * 2);
    ctx.fillStyle = "#0f131c";
    ctx.fill();
    ctx.lineWidth = 2;
    ctx.strokeStyle = item.color;
    ctx.stroke();
  }

  const ago = (SAMPLES - 1 - index) / SAMPLE_RATE;
  const title = ago < 0.05 ? "now" : `${ago.toFixed(1)}s ago`;
  const rows = series.map(item => ({ item, label: item.name, value: item.data[index]!.toFixed(1) }));
  ctx.font = "12px sans-serif";
  const labelWidth = Math.max(...rows.map(row => ctx.measureText(row.label).width));
  const valueWidth = Math.max(...rows.map(row => ctx.measureText(row.value).width));
  ctx.font = "600 12px sans-serif";
  const titleMetrics = ctx.measureText(title);
  const lineHeight = 18, pad = 10, gap = 16;
  const width = Math.max(titleMetrics.width, 14 + labelWidth + gap + valueWidth) + pad * 2;
  const height = pad * 2 + lineHeight * (rows.length + 1);
  let left = pointer.x + 14;
  if (left + width > CHART_W - 4) left = pointer.x - 14 - width;
  const top = Math.max(4, Math.min(CHART_H - height - 4, pointer.y - height / 2));

  ctx.fillStyle = "rgba(17, 21, 29, 0.92)";
  ctx.strokeStyle = "#2c3445";
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.roundRect(left + 0.5, top + 0.5, width, height, 8);
  ctx.fill();
  ctx.stroke();
  ctx.textBaseline = "middle";
  ctx.textAlign = "left";
  ctx.fillStyle = "#e5e7eb";
  ctx.fillText(title, left + pad, top + pad + lineHeight / 2);
  ctx.font = "12px sans-serif";
  rows.forEach((row, line) => {
    const y = top + pad + lineHeight * (line + 1.5);
    ctx.fillStyle = row.item.color;
    ctx.fillRect(left + pad, y - 4, 8, 8);
    ctx.fillStyle = "#aab2c2";
    ctx.textAlign = "left";
    ctx.fillText(row.label, left + pad + 14, y);
    ctx.fillStyle = "#f3f4f6";
    ctx.textAlign = "right";
    ctx.fillText(row.value, left + width - pad, y);
  });
}

function drawField(ctx: CanvasRenderingContext2D): void {
  ctx.setTransform(state.dpr, 0, 0, state.dpr, 0, 0);
  ctx.clearRect(0, 0, FIELD_W, FIELD_H);
  const backdrop = ctx.createRadialGradient(FIELD_W / 2, FIELD_H / 2, 0, FIELD_W / 2, FIELD_H / 2, FIELD_W / 1.6);
  backdrop.addColorStop(0, "#151b2b");
  backdrop.addColorStop(1, "#090b11");
  ctx.fillStyle = backdrop;
  ctx.beginPath();
  ctx.roundRect(0, 0, FIELD_W, FIELD_H, 10);
  ctx.fill();
  const { x, y, vx, vy } = state;
  for (let i = 0; i < state.count; i++) {
    const speed = Math.min(15, Math.floor(Math.hypot(vx[i]!, vy[i]!) / 14));
    ctx.fillStyle = hues[speed]!;
    ctx.beginPath();
    ctx.arc(x[i]!, y[i]!, 1.6, 0, Math.PI * 2);
    ctx.fill();
  }
}

function median(values: number[]): number {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[sorted.length >> 1] ?? 0;
}

function Panel({ id, width, height, onPointer, children }: {
  id: string; width: number; height: number; onPointer: (point: { x: number; y: number } | undefined) => void; children?: unknown;
}) {
  return (
    <View id={id} style={{ width, height, shrink: 0 }} onPointerMove={point => onPointer(point)} onPointerLeave={() => onPointer(undefined)}>
      {children as never}
    </View>
  );
}

setCount(Number(process.argv[2] ?? 2000));
for (let i = 0; i < SAMPLES; i++) {
  state.time += 1 / SAMPLE_RATE;
  addSample();
}

const app = createApp(() => (
  <Window title="Canvas live" width={800} height={712} minWidth={800} minHeight={712} position="center"
    style={{ background: "#0a0b0f", foreground: "#e5e7eb" }}>
    <Column gap={12} style={{ padding: 20 }}>
      <Row align="center" gap={14}>
        <Text size={18} weight={600}>Live metrics</Text>
        <View flex={1} />
        <Text id="fps" size={13} style={{ fontFamily: "monospace", foreground: "#86efac" }}>{readout.fps}</Text>
        <Text id="draw" size={13} style={{ fontFamily: "monospace", foreground: "#8b93a7" }}>{readout.draw}</Text>
        <Text id="phases" size={13} style={{ fontFamily: "monospace", foreground: "#8b93a7" }}>{readout.phases}</Text>
      </Row>
      <Panel id="chart-panel" width={CHART_W} height={CHART_H} onPointer={point => { state.chartPointer = point; if (!state.running) drawChart(chart); }}>
        <canvas id="chart" width={Math.round(CHART_W * state.dpr)} height={Math.round(CHART_H * state.dpr)}
          style={{ width: CHART_W, height: CHART_H }} ariaLabel="Streaming line chart" />
      </Panel>
      <Panel id="field-panel" width={FIELD_W} height={FIELD_H} onPointer={point => { state.fieldPointer = point; }}>
        <canvas id="field" width={Math.round(FIELD_W * state.dpr)} height={Math.round(FIELD_H * state.dpr)}
          style={{ width: FIELD_W, height: FIELD_H }} ariaLabel="Particle field" />
      </Panel>
      <Row align="center" gap={10}>
        <Button id="pause" variant="secondary" style={{ width: 96 }} onClick={() => setRunning(!state.running)}>{state.running ? "Pause" : "Resume"}</Button>
        <View flex={1} />
        <Text size={13} color="#8b93a7">particles</Text>
        <Button id="fewer" variant="secondary" style={{ width: 72 }} onClick={() => setCount(state.count - STEP)}>{`−${STEP}`}</Button>
        <Text id="count" size={16} style={{ width: 64, textAlign: "center", fontFamily: "monospace" }}>{readout.count}</Text>
        <Button id="more" variant="secondary" style={{ width: 72 }} onClick={() => setCount(state.count + STEP)}>{`+${STEP}`}</Button>
      </Row>
    </Column>
  </Window>
));
await app.ready;
/** The window's device pixel ratio: the canvases' bitmaps are sized by it (a new one resizes them). */
function setDpr(dpr: number): void {
  if (dpr === state.dpr || !(dpr > 0)) return;
  state.dpr = dpr;
  app.update();
}
setDpr((await app.inspect()).scale);

const chart = app.canvas("chart").getContext("2d");
const field = app.canvas("field").getContext("2d");

let last = performance.now();
let loop = 0;
const frame = (now: number) => {
  advance(Math.min(0.05, Math.max(0, now - last) / 1000));
  last = now;
  const started = performance.now();
  drawChart(chart);
  drawField(field);
  state.drawMs.push(performance.now() - started);
  loop = app.requestAnimationFrame(frame);
};

/** The button's label re-renders the tree; the canvases keep what they drew (their lists are not props). */
function setRunning(running: boolean): void {
  state.running = running;
  app.update();
  if (running) {
    last = performance.now();
    loop = app.requestAnimationFrame(frame);
  } else {
    app.cancelAnimationFrame(loop);
  }
}
loop = app.requestAnimationFrame(frame);

const meter = setInterval(async () => {
  const snapshot = await app.inspect().catch(() => undefined);
  // Moved to a screen of another scale: sharp there too.
  if (snapshot) setDpr(snapshot.scale);
  const phases = (await app.stats({ reset: true }).catch(() => undefined))?.native.phases;
  const draw = median(state.drawMs);
  state.drawMs.length = 0;
  batch(() => {
    readout.fps.value = snapshot ? `${snapshot.fps} fps` : "–";
    readout.draw.value = state.running ? `js ${draw.toFixed(1)} ms` : "paused";
    readout.phases.value = phases ? `paint ${phases.paint.p50.toFixed(1)} · present ${phases.present.p50.toFixed(1)} ms` : "native –";
  });
  const split = phases ? (["apply", "layout", "paint", "present"] as const).map(name => `${name}=${phases[name].p50}`).join(" ") : "";
  console.log(`canvas-live particles=${state.count} fps=${snapshot ? snapshot.fps : "timeout"} js=${draw.toFixed(2)}ms ${split}`);
}, 500);

await app.closed;
app.cancelAnimationFrame(loop);
clearInterval(meter);
