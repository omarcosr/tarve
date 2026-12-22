// Six self-running effects. Each performs on its own and answers to the pointer: move or press and it
// is yours, leave it alone for a moment and its guide takes over again.
// Left / Right or 1–6 change the effect, T tours them all.
// `bun showcase/showcase.tsx tidal` opens one; `--clean` leaves only the effect in a frameless
// window, `--size 1920x1080` sizes it and `--delay 3` keeps it black for 3 seconds first, for screen
// recordings; `--meter` logs the frame rate.
import { parseArgs } from "node:util";
import { Row, Text, View, Window, createApp, darkTheme, signal, viewport } from "@tarve/core";
import type { Effect, Frame, StagePointer } from "./stage";
import { infiniteType } from "./infinite-type";
import { mercury } from "./mercury";
import { murmuration } from "./murmuration";
import { pond } from "./pond";
import { portal } from "./portal";
import { tidal } from "./tidal";

const effects: readonly Effect[] = [tidal, murmuration, portal, mercury, infiniteType, pond];

const { values, positionals } = parseArgs({
  // `--tarve-script` and its siblings are the runtime's own.
  args: process.argv.slice(2).filter(arg => !arg.startsWith("--tarve-")),
  options: {
    clean: { type: "boolean" }, tour: { type: "boolean" }, meter: { type: "boolean" },
    size: { type: "string" }, delay: { type: "string" },
  },
  allowPositionals: true,
});
const wanted = positionals[0];
const first = wanted === undefined ? 0 : effects.findIndex(effect => effect.id === wanted);
if (first < 0) throw new Error(`No effect "${wanted}". There are: ${effects.map(effect => effect.id).join(", ")}.`);
const size = /^(\d+)x(\d+)$/.exec(values.size ?? "1280x720");
if (!size) throw new Error(`--size takes WIDTHxHEIGHT, such as 1920x1080; got "${values.size}".`);

/** Seconds without the user's pointer before the effect's guide takes it back. */
const IDLE = 3;
/** Seconds the curtain takes to close or open between two effects. */
const CURTAIN = 0.35;

const state = {
  index: first,
  next: undefined as number | undefined,
  tour: values.tour ?? false,
  /** Seconds the current effect has been on stage. */
  time: 0,
  /** Seconds the user's pointer has been idle. */
  idle: Infinity,
  user: { x: 0, y: 0, down: false },
  dpr: 1,
};
const pointer: StagePointer = { x: 0, y: 0, down: false, pressed: false, released: false, guided: true };
const curtain = signal(1);
const cursor = { left: signal(-100), top: signal(-100), opacity: signal(0), transform: signal({ scale: 1 }) };

function stageSize() {
  const { width, height } = viewport();
  return { width, height, unit: Math.min(width / 1280, height / 720), dpr: state.dpr };
}

function go(index: number): void {
  state.next = (index + effects.length) % effects.length;
}

function Caption({ effect }: { effect: Effect }) {
  return (
    <Row id="caption" align="end" style={{ position: "absolute", left: 28, right: 28, bottom: 22, pointerEvents: "none" }}>
      <View style={{ flex: 1 }}>
        <Text size={14} weight={650} color="#ffffff">{effect.title}</Text>
        <Text size={12} color="#ffffff99">{effect.caption}</Text>
      </View>
      <Row gap={6} align="center">
        {effects.map((item, index) => (
          <View key={item.id} style={{ width: index === state.index ? 22 : 6, height: 6, radius: 3, background: index === state.index ? "#ffffff" : "#ffffff55" }} />
        ))}
      </Row>
    </Row>
  );
}

function Showcase() {
  const stage = stageSize();
  const effect = effects[state.index]!;
  return (
    <Window title={`Tarve showcase — ${effect.title}`} width={Number(size![1])} height={Number(size![2])} minWidth={640} minHeight={360}
      position="center" frameless={values.clean} theme={darkTheme} style={{ background: effect.background, radius: 0, borderWidth: 0 }}>
      <View id="stage" style={{ position: "relative", flex: 1, overflow: "hidden", background: effect.background }}
        onPointerMove={({ x, y }) => { state.user.x = x; state.user.y = y; state.idle = 0; }}
        onPointerDown={({ button }) => { if (button === 0) { state.user.down = true; state.idle = 0; } }}
        onPointerUp={({ button }) => { if (button === 0) state.user.down = false; }}
        onPointerCancel={() => { state.user.down = false; }}
        onPointerLeave={() => { state.idle = IDLE; }}>
        <View key={effect.id} style={{ position: "absolute", left: 0, top: 0, width: stage.width, height: stage.height }}>
          {effect.View(stage)}
        </View>
        <View id="guide" style={{
          position: "absolute", left: cursor.left, top: cursor.top, width: 26, height: 26, radius: 13, pointerEvents: "none",
          opacity: cursor.opacity, transform: cursor.transform, background: "#ffffff40", borderWidth: 1.5, borderColor: "#ffffffcc",
          boxShadow: { y: 2, blur: 10, color: "#00000055" },
        }} />
        {values.clean ? null : <Caption effect={effect} />}
        <View id="curtain" style={{ position: "absolute", left: 0, top: 0, width: stage.width, height: stage.height, background: "#000000", opacity: curtain, pointerEvents: "none" }} />
      </View>
    </Window>
  );
}

const app = createApp(Showcase, { renderer: "gpu", renderAfterHandlers: false });
effects[state.index]!.enter?.(app);
await app.ready;

for (const [index] of effects.entries()) app.registerHotkey(String(index + 1), () => go(index));
app.registerHotkey("Right", () => go(state.index + 1));
app.registerHotkey("Left", () => go(state.index - 1));
app.registerHotkey("T", () => { state.tour = !state.tour; });

const measureScale = async () => {
  const snapshot = await app.inspect().catch(() => undefined);
  if (!snapshot || snapshot.scale === state.dpr) return;
  state.dpr = snapshot.scale;
  app.update();
};
await measureScale();
const scaleTimer = setInterval(measureScale, 1000);

function movePointer(effect: Effect, stage: ReturnType<typeof stageSize>): void {
  const guided = state.idle >= IDLE && !state.user.down;
  let next = state.user;
  if (guided) {
    const at = effect.guide(state.time);
    next = {
      x: stage.width / 2 + (at.x - 640) * stage.unit,
      y: stage.height / 2 + (at.y - 360) * stage.unit,
      down: at.down ?? false,
    };
  }
  pointer.pressed = next.down && !pointer.down;
  pointer.released = !next.down && pointer.down;
  pointer.x = next.x;
  pointer.y = next.y;
  pointer.down = next.down;
  pointer.guided = guided;
  cursor.left.value = pointer.x - 13;
  cursor.top.value = pointer.y - 13;
  cursor.opacity.value = guided && effect.ring !== false ? 0.9 : 0;
  if (pointer.pressed || pointer.released) cursor.transform.value = { scale: pointer.down ? 0.72 : 1 };
}

const jsTimes: number[] = [];
const meter = values.meter ? setInterval(async () => {
  const snapshot = await app.inspect().catch(() => undefined);
  const phases = (await app.stats({ reset: true }).catch(() => undefined))?.native.phases;
  const js = jsTimes.sort((a, b) => a - b)[jsTimes.length >> 1] ?? 0;
  jsTimes.length = 0;
  const native = phases ? (["apply", "layout", "paint", "present"] as const).map(name => `${name}=${phases[name].p50}`).join(" ") : "";
  console.log(`${effects[state.index]!.id} t=${state.time.toFixed(1)}s fps=${snapshot?.fps ?? "timeout"} js=${js.toFixed(2)}ms ${native}`);
}, 1000) : undefined;

let last = performance.now();
const opening = last + Number(values.delay ?? 0) * 1000;
const tick = (now: number) => {
  loop = app.requestAnimationFrame(tick);
  const dt = Math.min(0.05, Math.max(0, now - last) / 1000);
  last = now;
  if (now < opening) return;
  state.time += dt;
  state.idle += dt;

  if (state.next === undefined) {
    if (curtain.value > 0) curtain.value = Math.max(0, curtain.value - dt / CURTAIN);
    if (state.tour && state.time >= effects[state.index]!.loop) go(state.index + 1);
  } else if (curtain.value < 1) {
    curtain.value = Math.min(1, curtain.value + dt / CURTAIN);
  } else {
    state.index = state.next;
    state.next = undefined;
    state.time = 0;
    pointer.down = false;
    cursor.transform.value = { scale: 1 };
    effects[state.index]!.enter?.(app);
    app.update();
    return;
  }

  const effect = effects[state.index]!;
  const stage = stageSize();
  movePointer(effect, stage);
  const frame: Frame = { time: state.time, dt, ...stage, pointer };
  const started = performance.now();
  effect.frame?.(frame, app);
  if (meter) jsTimes.push(performance.now() - started);
};
let loop = app.requestAnimationFrame(tick);

await app.closed;
app.cancelAnimationFrame(loop);
clearInterval(scaleTimer);
clearInterval(meter);
