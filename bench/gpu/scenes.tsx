// Renderer benchmark app (bench/gpu/run.ts): a static dashboard of 48 cards over which SCENE
// changes a known share of the window every frame, driven at 60 updates per second.
//   static  nothing changes        caret   one 2x18 caret toggles
//   panel   one card's contents    spread  6 markers far apart
//   full    every card's text
// After WARMUP ms the stats are reset; after DURATION ms one JSON line goes to stdout.
import { Column, Row, Text, View, Window, createApp } from "@tarve/core";

const scene = process.env.SCENE ?? "static";
const warmup = Number(process.env.WARMUP ?? 1500);
const duration = Number(process.env.DURATION ?? 6000);
let tick = 0;

const palette = ["#2563eb", "#16a34a", "#dc2626", "#9333ea", "#ea580c", "#0891b2"];

function Card({ index }: { index: number }) {
  const live = scene === "full" || (scene === "panel" && index === 0);
  const value = live ? (index * 37 + tick * 13) % 1000 : index * 37;
  return (
    <Column style={{ flex: 1, height: 140, padding: 12, gap: 8, radius: 8, background: "#ffffff", borderWidth: 1, borderColor: "#e5e7eb" }}>
      <Row style={{ gap: 8, align: "center" }}>
        <View style={{ width: 12, height: 12, radius: 6, background: palette[index % palette.length] }} />
        <Text style={{ flex: 1 }}>Metric {index}</Text>
        {scene === "spread" && index % 9 === 0 ? (
          <View style={{ width: 14, height: 14, radius: 3, background: palette[(tick + index) % palette.length] }} />
        ) : null}
      </Row>
      <Text style={{ fontSize: 22 }}>{value} units</Text>
      <View style={{ height: 6, radius: 3, background: "#e5e7eb" }}>
        <View style={{ width: `${value / 10}%`, height: 6, radius: 3, background: palette[index % palette.length] }} />
      </View>
      <Text style={{ color: "#6b7280" }}>Updated {live ? tick : 0} frames ago</Text>
    </Column>
  );
}

function Dashboard() {
  return (
    <Window title="gpu bench" width={1280} height={800}>
      <Row flex={1} style={{ background: "#f3f4f6" }}>
        <Column style={{ width: 200, padding: 16, gap: 10, background: "#111827" }}>
          {Array.from({ length: 12 }, (_, i) => <Text key={i} style={{ color: "#e5e7eb" }}>Section {i}</Text>)}
        </Column>
        <Column flex={1} style={{ padding: 16, gap: 12 }}>
          <Row style={{ gap: 4, align: "center", height: 28 }}>
            <Text>Search: dashboard</Text>
            {scene === "caret" ? <View style={{ width: 2, height: 18, background: tick % 2 ? "#111827" : "#ffffff" }} /> : null}
          </Row>
          {Array.from({ length: 6 }, (_, row) => (
            <Row key={row} style={{ gap: 12 }}>
              {Array.from({ length: 8 }, (_, column) => <Card key={column} index={row * 8 + column} />)}
            </Row>
          ))}
        </Column>
      </Row>
    </Window>
  );
}

const sleep = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));
const app = createApp(Dashboard);
await app.ready;
const timer = scene === "static" ? undefined : setInterval(() => { tick++; app.update(); }, 1000 / 60);
await sleep(warmup);
await app.stats({ reset: true });
const cpuStart = process.cpuUsage();
const wallStart = performance.now();
await sleep(duration);
const cpu = process.cpuUsage(cpuStart);
const wall = performance.now() - wallStart;
const { native } = await app.stats();
clearInterval(timer);
const phases = native.phases ?? {};
console.log(JSON.stringify({
  cpuPercent: ((cpu.user + cpu.system) / 1000 / wall) * 100,
  frames: phases.frame?.count ?? 0,
  frame: phases.frame,
  present: phases.present,
  gpuTime: phases.gpu,
  gpuMb: native.memory?.current?.gpuMb,
}));
app.close();
process.exit(0);
