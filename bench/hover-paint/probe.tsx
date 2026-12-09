import { setTimeout as sleep } from "node:timers/promises";
import { Column, Glass, Input, Pressable, Row, Scroll, Text, View, Window, createApp, type Renderer } from "@tarve/core";

const scene = process.env.SCENE ?? "dashboard";
const samples = Number(process.env.HOVER_SAMPLES ?? 180);
const period = Number(process.env.HOVER_PERIOD ?? 17);
const renderer = (process.env.R ?? "cpu") as Renderer;
const palette = ["#3b82f6", "#0891b2", "#16a34a", "#7c3aed"];
const tileStyle = {
  width: 126, height: 77, radius: 8, padding: 8, borderWidth: 1,
  background: "#ffffff", borderColor: "#d8e2ef", foreground: "#253959",
  hover: { background: "#dceaff", borderColor: "#2563eb", foreground: "#183c89" },
};

function Dashboard() {
  const rows = scene === "small" ? 2 : 8;
  const columns = scene === "small" ? 3 : 9;
  return <Column padding={12} gap={7} style={{ background: "#f0f4fa", flex: 1 }}>
    <Text size={22} weight={650}>Resumo da operação</Text>
    {Array.from({ length: rows }, (_, row) => <Row key={row} gap={7}>
      {Array.from({ length: columns }, (_, col) => {
        const i = row * columns + col;
        return <Pressable key={i} id={`spot-${i}`} style={scene === "small" ? { ...tileStyle, group: true } : tileStyle}>
          <Column gap={2}>
            <Text size={11} color="currentColor" style={scene === "small" ? { groupHover: { foreground: "#c026d3" } } : undefined}>Fila {i + 1}</Text>
            <Text size={19} weight={650} color="currentColor">{(i * 171) % 1000}</Text>
            <View style={{ width: 92, height: 4, radius: 2, background: palette[i % 4] }} />
          </Column>
        </Pressable>;
      })}
    </Row>)}
  </Column>;
}

function Settings() {
  return <Column padding={16} gap={12} style={{ background: "#f5f6fc", flex: 1 }}>
    <Text size={22} weight={650}>Preferências</Text>
    <Row gap={12}>
      {Array.from({ length: 4 }, (_, column) => <Column key={column} padding={12} gap={9}
        style={{ width: 290, radius: 10, background: "#ffffff", borderWidth: 1, borderColor: "#d8e2ef" }}>
        <Text size={17} weight={600}>Perfil {column + 1}</Text>
        {Array.from({ length: 10 }, (_, row) => {
          const i = column * 10 + row;
          return <Row key={i} gap={8} align="center">
            <Column style={{ width: 123 }}>
              <Text size={13}>Regra {i + 1}</Text>
              <Input placeholder="Nome" style={{ height: 29 }} />
            </Column>
            <Pressable id={`spot-${i}`} style={{ ...tileStyle, width: 122, height: 40,
              hover: { background: "#dcfce7", borderColor: "#15803d", foreground: "#166534" } }}>
              <Text size={14} color="currentColor">Configurar</Text>
            </Pressable>
          </Row>;
        })}
      </Column>)}
    </Row>
  </Column>;
}

function Files() {
  return <Column padding={12} gap={10} style={{ background: "#f3f6fa", flex: 1 }}>
    <Text size={22} weight={650}>Documentos recentes</Text>
    <Scroll id="list" flex={1}><Column>
      {Array.from({ length: 1500 }, (_, i) => <Pressable key={i} id={`spot-${i}`}
        style={{ height: 34, shrink: 0, radius: 4, padding: 6,
          background: i % 2 ? "#f6f8fb" : "#ffffff", foreground: "#253959",
          hover: { background: "#dceaff", foreground: "#183c89" } }}>
        <Row gap={30}>
          <Text style={{ width: 270 }} color="currentColor">Relatório {i + 1000}.txt</Text>
          <Text style={{ width: 180 }} color="currentColor">Workspace {i % 8 + 1}</Text>
          <Text color="currentColor">Revisão {i % 4 + 1}</Text>
        </Row>
      </Pressable>)}
    </Column></Scroll>
  </Column>;
}

function Tile({ i }: { i: number }) {
  return <Pressable id={`spot-${i}`} style={tileStyle}>
    <Column gap={2}>
      <Text size={11} color="currentColor">Fila {i + 1}</Text>
      <Text size={19} weight={650} color="currentColor">{(i * 171) % 1000}</Text>
      <View style={{ width: 92, height: 4, radius: 2, background: palette[i % 4] }} />
    </Column>
  </Pressable>;
}

// The pane takes and loses hover as the pointer crosses into it: its rows inherit its colour.
function ScrollPane() {
  return <Row padding={12} gap={12} style={{ background: "#f0f4fa", flex: 1 }}>
    <Column gap={7}>{Array.from({ length: 8 }, (_, i) => <Tile key={i} i={i} />)}</Column>
    <Scroll id="pane" flex={1} style={{ radius: 8, padding: 8, background: "#ffffff", foreground: "#253959",
      hover: { background: "#f5f9ff", foreground: "#183c89", opacity: 0.92 } }}>
      <Column gap={4}>
        {Array.from({ length: 60 }, (_, row) => <Row key={row} gap={8} align="center">
          <Text style={{ width: 300 }} color="currentColor">Item {row + 1}</Text>
          <Pressable id={`spot-${row + 8}`} style={{ ...tileStyle, width: 122, height: 40 }}>
            <Text size={14} color="currentColor">Abrir</Text>
          </Pressable>
        </Row>)}
      </Column>
    </Scroll>
  </Row>;
}

// Tiles 7 px beside the liquid glass lie in what its blur reads, outside the quad it draws.
// The plain blur (`backdropBlur`) reads inside its box only: at fractional offsets its edge
// pixel falls into the tile next to the one its region ends in. It covers no tile's centre,
// where the pointer goes.
function GlassBar() {
  const grid = (from: number) => <Column gap={7}>
    {Array.from({ length: 8 }, (_, row) => <Row key={row} gap={7}>
      {Array.from({ length: 3 }, (_, col) => <Tile key={col} i={from + row * 3 + col} />)}
    </Row>)}
  </Column>;
  return <Row padding={12} gap={7} style={{ background: "#f0f4fa", flex: 1, position: "relative" }}>
    {grid(0)}
    <Glass id="bar" tint="#ffffff30" radius={16} shadow={false} material={{ blur: 16, refraction: 12, highlight: 1 }}
      style={{ width: 220 }} />
    {grid(24)}
    <View id="frost" style={{ position: "absolute", left: 140.6, top: 305.4, width: 255.8, height: 30.3,
      radius: 10, backdropBlur: 8, background: "#ffffff40" }} />
  </Row>;
}

const start = performance.now();
const app = createApp(() => <Window title="Tarve hover benchmark" width={1220} height={718}>
  {scene === "settings" ? <Settings /> : scene === "files" ? <Files /> : scene === "scroll" ? <ScrollPane />
    : scene === "glass" ? <GlassBar /> : <Dashboard />}
</Window>, { debug: true, renderer });

const errors: string[] = [];
app.onEvent(event => { if (event.type === "error") errors.push(event.message); });
const mark = async (name: string) => { console.log("@mark " + name); await sleep(240); };
function hoverAndFrame(target: { id: string; x: number; y: number; width: number; height: number }): Promise<number> {
  return new Promise((resolve, reject) => {
    const began = performance.now();
    let entered = false;
    const timeout = setTimeout(() => {
      off();
      reject(new Error(`No frame for ${target.id}, entered=${entered}`));
    }, 10_000);
    const off = app.onEvent(event => {
      if (event.type === "hover" && event.id === target.id && event.entered) entered = true;
      if (event.type !== "frame" || !entered) return;
      clearTimeout(timeout);
      off();
      resolve(performance.now() - began);
    });
    app.debug({ type: "input", action: "move", x: target.x + target.width / 2, y: target.y + target.height / 2 });
  });
}

const phase = (value: { p50: number; p95: number; p99: number } | undefined) =>
  value && [value.p50, value.p95, value.p99];
try {
  await app.ready;
  const firstFrameMs = performance.now() - start;
  app.debug({ type: "input", action: "move", x: 1, y: 1 });
  await sleep(500);
  const initial = await app.inspect();
  const targets = initial.nodes.filter(node => /^spot-\d+$/.test(node.id) &&
    node.width > 0 && node.height > 0 && node.x >= 0 && node.y >= 0 &&
    node.x + node.width <= initial.width && node.y + node.height <= initial.height);
  if (targets.length < 5) throw new Error(`Only ${targets.length} visible controls`);
  await mark("idle-start");
  await mark("idle-end");
  await mark("busy-start");
  await app.stats({ reset: true });
  const began = performance.now();
  const timings: number[] = [];
  for (let i = 0; i < samples; i++) {
    const target = targets[(i * 7) % targets.length]!;
    timings.push(await hoverAndFrame(target));
    const remaining = began + (i + 1) * period - performance.now();
    if (remaining > 0) await sleep(remaining);
  }
  // The frame event fires before paint. The inspection waits for the window thread.
  const final = await app.inspect();
  const busyMs = performance.now() - began;
  await mark("busy-end");
  if (errors.length || final.frames - initial.frames < samples) {
    throw new Error(JSON.stringify({ errors, frames: final.frames - initial.frames }));
  }
  const { native } = await app.stats();
  const sorted = [...timings].sort((a, b) => a - b);
  if (process.env.HOVER_CAPTURE) await app.capture(process.env.HOVER_CAPTURE);
  console.log(JSON.stringify({
    scene, renderer, firstFrameMs, busyMs, busyFrames: final.frames - initial.frames, actions: samples,
    nodes: initial.nodes.length, changes: targets.length,
    latencyMs: [0.5, 0.95, 0.99].map(p => +sorted[Math.ceil(p * sorted.length) - 1]!.toFixed(3)),
    paintMs: phase(native.phases?.paint), presentMs: phase(native.phases?.present),
    layoutMs: phase(native.phases?.layout), frameMs: phase(native.phases?.frame),
    presents: native.phases?.present?.count,
    gpuMb: native.memory?.current?.gpuMb,
  }));
} finally {
  app.close();
  await app.closed;
}
