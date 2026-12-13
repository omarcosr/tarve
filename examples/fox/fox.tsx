// Model viewer: a glTF fox (Khronos sample) drawn by the native 3D renderer, its animation
// clips switched from the UI. Drag to orbit, wheel to zoom, right-drag to pan.
import { pathToFileURL } from "node:url";
import { resolve } from "node:path";
import { Button, Column, Link, Row, Spinner, Text, ToggleGroup, Window, createApp, darkTheme } from "@tarve/core";
import fox from "../assets/models/Fox.glb" with { type: "file" };

const credits = pathToFileURL(resolve(import.meta.dirname, "../assets/models/CREDITS.md")).href;
const speeds = ["0.5", "1", "2"] as const;

const state = {
  status: "loading" as "loading" | "ready" | "error",
  error: "",
  /** The file's clips, from onLoad. */
  clips: [] as string[],
  clip: "Survey",
  speed: "1" as (typeof speeds)[number],
  playing: true,
};

function Viewport() {
  return (
    <scene id="viewport" style={{ flex: 1, minHeight: 0, radius: 12 }} background="#1b1f2a" ambient={{ color: "#c8d4ff", intensity: 250 }}>
      <camera position={[3.2, 2.2, 4.2]} lookAt={[0, 0.8, 0]} fov={45} orbit={{ target: [0, 0.8, 0], minDistance: 2, maxDistance: 12 }} />
      <light type="directional" color="#fff4e0" intensity={6000} rotation={[-0.9, 0.6, 0]} shadows />
      <mesh geometry={{ type: "plane", size: [14, 14] }} material={{ color: "#2b3242", roughness: 0.9 }} />
      <model id="fox" src={fox} scale={0.02}
        animation={{ clip: state.clip, speed: Number(state.speed), playing: state.playing }}
        onLoad={({ clips }) => {
          state.status = "ready";
          state.clips = clips;
          if (!clips.includes(state.clip) && clips[0]) state.clip = clips[0];
        }}
        onError={({ message }) => { state.status = "error"; state.error = message; }} />
    </scene>
  );
}

function Status() {
  if (state.status === "loading") {
    return <Row gap={8}><Spinner size={14} /><Text size={13} color="#9aa3b5">Loading Fox.glb…</Text></Row>;
  }
  if (state.status === "error") return <Text id="error" size={13} color="#f87171">Could not load the model: {state.error}</Text>;
  return <Text id="clips" size={13} color="#9aa3b5">{state.clips.length} clips: {state.clips.join(", ")}</Text>;
}

function Controls() {
  const ready = state.status === "ready";
  return (
    <Row gap={12} style={{ shrink: 0, wrap: true }}>
      <ToggleGroup id="clip" type="single" value={state.clip} disabled={!ready}
        items={(state.clips.length ? state.clips : ["Survey", "Walk", "Run"]).map(clip => ({ value: clip, label: clip }))}
        onValueChange={value => { if (typeof value === "string" && value) state.clip = value; }} />
      <ToggleGroup id="speed" type="single" value={state.speed} disabled={!ready}
        items={speeds.map(speed => ({ value: speed, label: `${speed}×` }))}
        onValueChange={value => { const speed = speeds.find(option => option === value); if (speed) state.speed = speed; }} />
      <Button id="play" variant="secondary" disabled={!ready} style={{ width: 96 }}
        onClick={() => { state.playing = !state.playing; }}>{state.playing ? "Pause" : "Play"}</Button>
    </Row>
  );
}

function FoxView() {
  return (
    <Window title="Fox — glTF model viewer" width={960} height={720} minWidth={640} minHeight={480} theme={darkTheme}
      style={{ background: "#11141b", foreground: "#e5e7eb" }}>
      <Column flex={1} gap={12} padding={16} style={{ minHeight: 0 }}>
        <Viewport />
        <Status />
        <Controls />
        <Row gap={4}>
          <Text size={12} color="#6b7385">Fox by PixelMannen (CC0), rigged and animated by tomkranis (CC BY 4.0), glTF by AsoboStudio and scurest (CC BY 4.0).</Text>
          <Link href={credits} style={{ fontSize: 12 }}>Credits</Link>
        </Row>
      </Column>
    </Window>
  );
}

createApp(FoxView);
