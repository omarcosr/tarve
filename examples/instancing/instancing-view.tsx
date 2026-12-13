import { Button, Column, Instances, Row, Text, View, Window, batch, memo, signal, type ScenePointerEvent } from "@tarve/core";

const steps = [-5000, -1000, 1000, 5000] as const;
const target = 60;
const bars = 40;
const spacing = 0.8;
const cube = { type: "box", size: [0.5, 0.5, 0.5] } as const;

export const state = {
  count: 0,
  /** 7 numbers per cube: x, y, z, rx, ry, rz, scale. Replaced, never changed in place, when the count changes. */
  transforms: [] as number[],
  hovered: null as number | null,
  clicked: null as number | null,
  fps: 0,
  history: [] as number[],
};

const meter = {
  fps: signal("0"),
  tone: signal(fpsColor(0)),
  phases: signal(""),
  bars: Array.from({ length: bars }, () => ({ height: signal(2), tone: signal("#262c3b") })),
};

/** Cubes on a square grid around the origin, each turned and lifted a little by its index. */
export function setCount(count: number): void {
  state.count = Math.max(0, Math.round(count));
  const side = Math.ceil(Math.sqrt(state.count));
  const transforms: number[] = [];
  for (let index = 0; index < state.count; index++) {
    const x = (index % side - (side - 1) / 2) * spacing;
    const z = (Math.floor(index / side) - (side - 1) / 2) * spacing;
    const y = Math.sin(x * 0.35) * Math.cos(z * 0.35) * 1.5;
    transforms.push(x, y, z, index * 0.13, index * 0.37, 0, 0.6 + (index % 5) * 0.1);
  }
  state.transforms = transforms;
  if (state.hovered !== null && state.hovered >= state.count) state.hovered = null;
  if (state.clicked !== null && state.clicked >= state.count) state.clicked = null;
}

/** Shows the latest reading in the meter through its signals: the tree does not render again. */
export function showReading(phases: string): void {
  const values = state.history.slice(-bars);
  batch(() => {
    meter.fps.value = state.fps.toFixed(0);
    meter.tone.value = fpsColor(state.fps);
    meter.phases.value = phases;
    meter.bars.forEach((bar, index) => {
      const value = values[values.length - bars + index];
      bar.height.value = value === undefined ? 2 : Math.max(3, Math.min(1, value / target) * 18);
      bar.tone.value = value === undefined ? "#262c3b" : fpsColor(value);
    });
  });
}

function fpsColor(fps: number): string {
  return fps >= target * 0.9 ? "#86efac" : fps >= target * 0.5 ? "#fbbf24" : "#f87171";
}

const pick = (event: ScenePointerEvent) => { state.clicked = event.index ?? null; };
// No onPointerLeave: the highlight drawn over the hovered cube takes the pointer from it. The
// highlight moves on to the next cube entered and goes when the pointer leaves the scene.
const enter = (event: ScenePointerEvent) => { state.hovered = event.index ?? null; };

/** Reused while the transforms are the same array: hovering re-renders the highlight, not 10,000 cubes. */
const Grid = memo(({ transforms }: { transforms: number[] }) => (
  <Instances id="cubes" geometry={cube} material={{ color: "#5b8def", roughness: 0.45, metallic: 0.1 }} instances={transforms}
    onClick={pick} onPointerEnter={enter} />
));

function Highlight({ index }: { index: number }) {
  const [x, y, z, rx, ry, rz, scale] = state.transforms.slice(index * 7, index * 7 + 7) as [number, number, number, number, number, number, number];
  return (
    <mesh id="highlight" geometry={cube} position={[x, y, z]} rotation={[rx, ry, rz]} scale={scale * 1.3}
      material={{ color: "#fdcb5c", emissive: "#fdcb5c", emissiveIntensity: 2 }} />
  );
}

function Stage() {
  const extent = Math.ceil(Math.sqrt(Math.max(1, state.count))) * spacing;
  return (
    <scene id="stage" style={{ flex: 1, minHeight: 0 }} background="#0a0b0f" ambient={{ intensity: 400 }}
      onPointerLeave={() => { state.hovered = null; }}>
      <camera position={[0, extent * 0.55, extent * 0.85]} lookAt={[0, 0, 0]} far={extent * 4} orbit />
      <light type="directional" intensity={7000} rotation={[-1, 0.5, 0]} />
      <group id="turntable" spin={[0, 0.15, 0]}>
        <Grid transforms={state.transforms} />
        {state.hovered !== null && <Highlight index={state.hovered} />}
      </group>
    </scene>
  );
}

function Meter() {
  return (
    <Column gap={8} style={{ position: "absolute", left: 12, top: 12, width: 220, padding: 12, radius: 10, background: "#11151dd9" }}>
      <Row align="end" gap={8}>
        <Text id="fps-value" size={28} style={{ foreground: meter.tone, lineHeight: 1, fontFamily: "monospace" }}>{meter.fps}</Text>
        <Text size={13} color="#8b93a7">fps</Text>
      </Row>
      <Row id="fps-graph" align="end" gap={1} style={{ height: 18 }}>
        {meter.bars.map((bar, index) => <View key={index} style={{ flex: 1, height: bar.height, background: bar.tone }} />)}
      </Row>
      <Text id="phases" size={11} color="#8b93a7" style={{ fontFamily: "monospace" }}>{meter.phases}</Text>
    </Column>
  );
}

function Picked() {
  const line = (label: string, index: number | null) => index === null ? `${label} —` : `${label} #${index}`;
  return (
    <Column gap={4} style={{ position: "absolute", right: 12, top: 12, padding: 12, radius: 10, background: "#11151dd9" }}>
      <Text id="hovered" size={13} style={{ fontFamily: "monospace" }}>{line("hover", state.hovered)}</Text>
      <Text id="clicked" size={13} style={{ fontFamily: "monospace" }}>{line("click", state.clicked)}</Text>
    </Column>
  );
}

function Controls() {
  const button = (delta: number) => (
    <Button key={delta} id={`count${delta > 0 ? "+" : ""}${delta}`} variant="secondary" style={{ width: 84 }}
      onClick={() => setCount(state.count + delta)}>{delta > 0 ? `+${delta}` : `−${-delta}`}</Button>
  );
  return (
    <Row align="center" justify="center" gap={10} style={{ height: 72, shrink: 0, background: "#11141a" }}>
      {button(steps[0])}
      {button(steps[1])}
      <Text id="count" size={20} style={{ width: 96, textAlign: "center", fontFamily: "monospace" }}>{String(state.count)}</Text>
      {button(steps[2])}
      {button(steps[3])}
    </Row>
  );
}

export function InstancingView() {
  return (
    <Window title={`Instancing — ${state.count} cubes`} width={1100} height={800} minWidth={640} minHeight={480}
      style={{ background: "#0a0b0f", foreground: "#e5e7eb" }}>
      <Column flex={1} style={{ minHeight: 0 }}>
        <View flex={1} style={{ minHeight: 0 }}>
          <Stage />
          <Meter />
          <Picked />
        </View>
        <Controls />
      </Column>
    </Window>
  );
}
