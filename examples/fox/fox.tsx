// Model viewer: a glTF fox (Khronos sample) drawn by the native 3D renderer, its animation
// clips switched from the UI. Drag to orbit, wheel to zoom, right-drag to pan. "Fire fox" sets it
// ablaze: a GPU fluid simulation in its own WGSL (fire.tsx) heated by the fox's animated skin.
// "Ice fox" turns it to ice (solid or clear), a freezing mist breathed off its skin (frost.tsx).
import { pathToFileURL } from "node:url";
import { resolve } from "node:path";
import { Button, Column, Link, Row, Spinner, Text, ToggleGroup, Window, createApp, darkTheme, memo } from "@tarve/core";
import fox from "../assets/models/Fox.glb" with { type: "file" };
import { FireVolume } from "./fire";
import { FrostVolume, iceMaterial } from "./frost";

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
  fire: false,
  /** 0 (no fire) to 1 (ablaze), eased so lighting fades in and out. */
  fireLevel: 0,
  fireLight: 0,
  /** The body's flickering glow while it burns. */
  bodyGlow: 0,
  /** The fox's vertex and triangle counts, from onLoad: its skin heats the simulation. */
  vertices: 0,
  triangles: 0,
  /** Seconds since it was extinguished: the simulation runs on until its fire has died out. */
  embersFor: Infinity,
  ice: false,
  iceLook: "solid" as keyof typeof iceMaterial,
  /** 0 (no ice) to 1 (frozen), eased as fireLevel. */
  iceLevel: 0,
  /** Seconds since it thawed: its mist runs on until it has gone. */
  thawedFor: Infinity,
};

/** Seconds the fire takes to die out once extinguished, and the mist to clear once thawed. */
const DYING = 3;

/** `level` eased towards `on`, settling at 1: what still fades then is lost in the effect's light. */
function ease(level: number, on: boolean, dt: number): number {
  const next = level + ((on ? 1 : 0) - level) * Math.min(1, dt * 4);
  return on && next > 1 - 1e-5 ? 1 : next;
}

const burning = () => state.fire || state.embersFor < DYING;
const freezing = () => state.ice || state.thawedFor < DYING;

/** One frame of the lighting around the fire and the ice: eased in and out, the fire's flickering. */
function stepFire(dt: number, time: number): void {
  state.fireLevel = ease(state.fireLevel, state.fire, dt);
  state.iceLevel = ease(state.iceLevel, state.ice, dt);
  state.embersFor = state.fire ? 0 : state.embersFor + dt;
  state.thawedFor = state.ice ? 0 : state.thawedFor + dt;
  const flicker = 0.82 + 0.12 * Math.sin(time * 13) + 0.08 * Math.sin(time * 29 + 1.3);
  state.fireLight = 450000 * state.fireLevel * flicker;
  state.bodyGlow = 1.2 * state.fireLevel * flicker;
}

/** The fox runs in place, so its flames stream back (z, m/s) faster as it walks and runs. */
function wind(): number {
  const speed = state.playing ? ({ Survey: 0.3, Walk: 2, Run: 5 }[state.clip] ?? 1) * Number(state.speed) : 0;
  return -speed;
}

let loop: number | undefined;
let last = 0;
function fireFrame(now: number): void {
  stepFire(Math.min(0.05, Math.max(0, now - last) / 1000), now / 1000);
  last = now;
  if (!burning()) state.fireLevel = state.fireLight = state.bodyGlow = 0;
  if (!freezing()) state.iceLevel = 0;
  loop = burning() || freezing() ? app.requestAnimationFrame(fireFrame) : undefined;
  app.update();
}

/** Sets it ablaze or frozen (putting out the other), or back to a fox. */
function toggle(effect: "fire" | "ice"): void {
  const on = !state[effect];
  state.fire = effect === "fire" && on;
  state.ice = effect === "ice" && on;
  if (on && loop === undefined) {
    last = performance.now();
    loop = app.requestAnimationFrame(fireFrame);
  }
}

/** `from` to `to` (#rrggbb) by `t` in 0..1. */
function mix(from: string, to: string, t: number): string {
  const channel = (hex: string, at: number) => parseInt(hex.slice(at, at + 2), 16);
  return "#" + [1, 3, 5].map(at => Math.round(channel(from, at) + (channel(to, at) - channel(from, at)) * t).toString(16).padStart(2, "0")).join("");
}

function Viewport() {
  const level = state.fireLevel;
  const cold = state.iceLevel;
  // The fox's skin is written and simulated only while it burns or breathes mist.
  const ready = state.triangles > 0;
  const fire = ready && burning();
  const frost = ready && freezing();
  const skin = fire || frost;
  /** A colour of the day, of the ice and of the fire, as they are. */
  const shade = (day: string, ice: string, fire: string) => mix(cold > 0 ? mix(day, ice, cold) : day, fire, level);
  return (
    <scene id="viewport" style={{ flex: 1, minHeight: 0, radius: 12 }} background={shade("#1b1f2a", "#0a1422", "#060303")}
      bloom={level > 0 || cold > 0}
      ambient={{ color: shade("#c8d4ff", "#9cc8ff", "#ffb48a"), intensity: Math.max(0, 250 - 235 * level - 150 * cold) }}>
      <camera position={[3.2, 2.2, 4.2]} lookAt={[0, 0.8, 0]} fov={45} orbit={{ target: [0, 0.8, 0], minDistance: 2, maxDistance: 12 }} />
      {/* Out once ablaze or frozen, its shadows with it (the ice casts none). */}
      <light type="directional" color="#fff4e0" intensity={6000 * (1 - level) * (1 - cold)} rotation={[-0.9, 0.6, 0]} shadows
        visible={level < 1 && cold < 1} />
      <light type="point" color="#ff7a2a" intensity={state.fireLight} range={8} position={[0, 1.6, -0.2]} visible={level > 0} />
      {cold > 0 ? <light type="point" color="#8fd0ff" intensity={60000 * cold} range={8} position={[0.6, 2.4, 1]} /> : null}
      {/* Just below the fire volume's floor, which would otherwise fight it for depth. */}
      <mesh geometry={{ type: "plane", size: [14, 14] }} position={[0, -0.001, 0]}
        material={{ color: shade("#2b3242", "#1c2a3a", "#0d0706"), roughness: 0.9 - 0.5 * cold }} />
      {skin ? <buffer name="foxVertices" size={state.vertices * 16} /> : null}
      {skin ? <buffer name="foxTriangles" size={state.triangles * 12} dataType="u32" /> : null}
      {fire
        ? <FireVolume triangles={state.triangles} points="foxVertices" indices="foxTriangles"
          emit={state.fire ? 24 : 0} wind={wind()} intensity={16} />
        : null}
      {frost
        ? <FrostVolume triangles={state.triangles} points="foxVertices" indices="foxTriangles"
          emit={state.ice ? 5 : 0} wind={wind()} />
        : null}
      <model id="fox" src={fox} scale={0.02} vertices={skin ? "foxVertices" : undefined}
        indices={skin ? "foxTriangles" : undefined}
        // Its body is fire only while lit: an additive body fading out would look like glass, so
        // put out it is the fox again at once, the flames left in the air dying out on their own.
        // Ice likewise, its mist clearing on its own.
        material={state.fire ? {
          color: "#000000", roughness: 1, blend: "additive", emissive: "#ff5508", emissiveIntensity: state.bodyGlow,
        } : state.ice ? iceMaterial[state.iceLook] : undefined}
        animation={{ clip: state.clip, speed: Number(state.speed), playing: state.playing }}
        onLoad={({ clips, vertices, triangles }) => {
          state.status = "ready";
          state.clips = clips;
          state.vertices = vertices;
          state.triangles = triangles;
          if (!clips.includes(state.clip) && clips[0]) state.clip = clips[0];
        }}
        onError={({ message }) => { state.status = "error"; state.error = message; }} />
    </scene>
  );
}

// Memos, reused through the burning's frames: each shows only its props.
const Status = memo(function Status({ status, error, clips }: { status: typeof state.status; error: string; clips: string[] }) {
  if (status === "loading") {
    return <Row gap={8}><Spinner size={14} /><Text size={13} color="#9aa3b5">Loading Fox.glb…</Text></Row>;
  }
  if (status === "error") return <Text id="error" size={13} color="#f87171">Could not load the model: {error}</Text>;
  return <Text id="clips" size={13} color="#9aa3b5">{clips.length} clips: {clips.join(", ")}</Text>;
});

const Controls = memo(function Controls({ ready, clips, clip, speed, playing, fire, ice, iceLook }: {
  ready: boolean; clips: string[]; clip: string; speed: (typeof speeds)[number]; playing: boolean; fire: boolean;
  ice: boolean; iceLook: typeof state.iceLook;
}) {
  return (
    <Row gap={12} style={{ shrink: 0, wrap: true }}>
      <ToggleGroup id="clip" type="single" value={clip} disabled={!ready}
        items={(clips.length ? clips : ["Survey", "Walk", "Run"]).map(name => ({ value: name, label: name }))}
        onValueChange={value => { if (typeof value === "string" && value) state.clip = value; }} />
      <ToggleGroup id="speed" type="single" value={speed} disabled={!ready}
        items={speeds.map(option => ({ value: option, label: `${option}×` }))}
        onValueChange={value => { const chosen = speeds.find(option => option === value); if (chosen) state.speed = chosen; }} />
      <Button id="play" variant="secondary" disabled={!ready} style={{ width: 96 }}
        onClick={() => { state.playing = !state.playing; }}>{playing ? "Pause" : "Play"}</Button>
      <Button id="fire" variant={fire ? "destructive" : "outline"} disabled={!ready} style={{ width: 120 }}
        onClick={() => toggle("fire")}>{fire ? "Extinguish" : "Fire fox"}</Button>
      <Button id="ice" variant={ice ? "secondary" : "outline"} disabled={!ready} style={{ width: 120 }}
        onClick={() => toggle("ice")}>{ice ? "Thaw" : "Ice fox"}</Button>
      {ice
        ? <ToggleGroup id="iceLook" type="single" value={iceLook}
          items={[{ value: "solid", label: "Solid" }, { value: "clear", label: "Clear" }]}
          onValueChange={value => { if (value === "solid" || value === "clear") state.iceLook = value; }} />
        : null}
    </Row>
  );
});

function FoxView() {
  return (
    <Window title="Fox — glTF model viewer" width={960} height={720} minWidth={640} minHeight={480} theme={darkTheme}
      style={{ background: "#11141b", foreground: "#e5e7eb" }}>
      <Column flex={1} gap={12} padding={16} style={{ minHeight: 0 }}>
        <Viewport />
        <Status status={state.status} error={state.error} clips={state.clips} />
        <Controls ready={state.status === "ready"} clips={state.clips} clip={state.clip} speed={state.speed}
          playing={state.playing} fire={state.fire} ice={state.ice} iceLook={state.iceLook} />
        <Row gap={4}>
          <Text size={12} color="#6b7385">Fox by PixelMannen (CC0), rigged and animated by tomkranis (CC BY 4.0), glTF by AsoboStudio and scurest (CC BY 4.0).</Text>
          <Link href={credits} style={{ fontSize: 12 }}>Credits</Link>
        </Row>
      </Column>
    </Window>
  );
}

const app = createApp(FoxView);
await app.closed;
if (loop !== undefined) app.cancelAnimationFrame(loop);
