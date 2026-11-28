import { Text, View, Window, createApp } from "@tarve/core";

// The system blur under one box of a larger see-through window (Windows 11, D3D11):
// `bun examples/window-backdrop/window-backdrop.tsx [radius]`. The pill is 500 × 120 at (50, 60)
// in a 700 × 300 window that never takes the foreground, as a dock does.
const radius = Number(process.argv[2] ?? 12);

const app = createApp(() => (
  <Window title="Window backdrop" width={700} height={300} position={{ x: 150, y: 150 }} frameless chrome="none"
    backdrop="transparent" activation="never" level="alwaysOnTop" skipTaskbar resizable={false}
    style={{ background: "#00000000" }}>
    <View style={{ position: "absolute", left: 50, top: 60, width: 500, height: 120, radius, windowBackdrop: "blur",
      background: "#ffffff1a", align: "center", justify: "center" }}>
      <Text style={{ fontSize: 16, foreground: "#18181b" }}>windowBackdrop · radius {radius}</Text>
    </View>
    <View style={{ position: "absolute", left: 600, top: 20, width: 80, height: 80, background: "#0000ff" }} />
  </Window>
));
await app.ready;
await app.closed;
