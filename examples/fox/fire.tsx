// The fire fox's fire: a GPU fluid simulation (after three.js's webgpu_volume_fire) in the app's own
// WGSL. The fox's animated vertices heat the cells they pass through; the heat rises, swirls and
// cools in a velocity field kept divergence-free, and a box ray-marches the result additively.
// The ice fox's frost (frost.tsx) runs the same simulation with cold that sinks.
import { memo } from "@tarve/core";

/** The volume: DIMS cells of H metres from ORIGIN, around the fox and the room its flames rise into. */
const DIMS = [48, 72, 96] as const;
const H = 1 / 24;
const ORIGIN = [-1, 0, -2.2] as const;
const SIZE = DIMS.map(cells => cells * H) as [number, number, number];
const CENTER = ORIGIN.map((start, axis) => start + SIZE[axis]! / 2) as [number, number, number];
const CELLS = DIMS[0] * DIMS[1] * DIMS[2];
const GRID = DIMS.map(cells => cells / 4) as [number, number, number];
const JACOBI_STEPS = 6;

export const common = `
const DIMS = vec3<i32>(${DIMS.join(", ")});
const H = ${H};
const ORIGIN = vec3<f32>(${ORIGIN.map(value => value.toFixed(4)).join(", ")});

fn outside(id: vec3<u32>) -> bool { return any(id >= vec3<u32>(DIMS)); }
fn at(c: vec3<i32>) -> vec3<i32> { return clamp(c, vec3<i32>(0), DIMS - 1); }
fn index(c: vec3<i32>) -> u32 { return u32(c.x + DIMS.x * (c.y + DIMS.y * c.z)); }
fn centre(c: vec3<i32>) -> vec3<f32> { return ORIGIN + (vec3<f32>(c) + 0.5) * H; }
/** How far a velocity (m/s) moves in texture coordinates over dt. */
fn travel(v: vec3<f32>, dt: f32) -> vec3<f32> { return v * dt / (H * vec3<f32>(DIMS)); }
fn step_time() -> f32 { return min(delta_time(), 1.0 / 30.0); }

fn hash(p: vec3<f32>) -> f32 {
  let q = fract(p * 0.3183099 + vec3<f32>(0.1, 0.2, 0.3)) * 17.0;
  return fract(q.x * q.y * q.z * (q.x + q.y + q.z));
}
fn noise(p: vec3<f32>) -> f32 {
  let i = floor(p);
  let f = fract(p);
  let u = f * f * (3.0 - 2.0 * f);
  return mix(
    mix(mix(hash(i), hash(i + vec3<f32>(1.0, 0.0, 0.0)), u.x),
        mix(hash(i + vec3<f32>(0.0, 1.0, 0.0)), hash(i + vec3<f32>(1.0, 1.0, 0.0)), u.x), u.y),
    mix(mix(hash(i + vec3<f32>(0.0, 0.0, 1.0)), hash(i + vec3<f32>(1.0, 0.0, 1.0)), u.x),
        mix(hash(i + vec3<f32>(0.0, 1.0, 1.0)), hash(i + vec3<f32>(1.0, 1.0, 1.0)), u.x), u.y),
    u.z);
}
`;

/** Fixed-point scale of the heat the skin deposits per cell (atomics add integers). */
const DEPOSIT = 4096;

/** Smoke below this is not drawn. */
export const VISIBLE = 0.002;
/** Heat at or below this glows not at all (where the colour ramp starts). */
const GLOW = 0.05;

/**
 * Each triangle of the fox's skin heats the cells it passes through this frame: sampled on a grid
 * finer than a cell, each sample spread over the 8 cells around it, the heat per cell being the
 * skin's area in it (in cell faces), so the whole surface burns evenly. A workgroup takes a
 * triangle, its 64 threads sharing out the samples. It also empties the gas bounds advectGas finds.
 */
const splat = common + `
fn heat(at: vec3<f32>, amount: f32) {
  let p = (at - ORIGIN) / H - 0.5;
  let base = vec3<i32>(floor(p));
  let f = p - floor(p);
  for (var corner = 0; corner < 8; corner++) {
    let side = vec3<i32>(corner & 1, (corner >> 1) & 1, corner >> 2);
    let c = base + side;
    let w = mix(1.0 - f, f, vec3<f32>(side));
    if all(c >= vec3<i32>(0)) && all(c < DIMS) {
      atomicAdd(&burning[index(c)], u32(w.x * w.y * w.z * amount * ${DEPOSIT}.0));
    }
  }
}

@compute @workgroup_size(64)
fn main(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) local: u32) {
  if group.x == 0u && local < 12u { bounds[local] = 0u; }
  let t = group.x;
  if t * 3u + 2u >= arrayLength(&triangles) { return; }
  let a = points[triangles[t * 3u]].xyz;
  let b = points[triangles[t * 3u + 1u]].xyz;
  let c = points[triangles[t * 3u + 2u]].xyz;
  let longest = max(length(b - a), max(length(c - b), length(a - c)));
  let n = u32(clamp(ceil(longest / (H * 0.5)), 1.0, 32.0));
  let samples = f32((n + 1u) * (n + 2u) / 2u);
  let amount = length(cross(b - a, c - a)) * 0.5 / (H * H) / samples;
  for (var i = local / 8u; i <= n; i += 8u) {
    for (var j = local % 8u; i + j <= n; j += 8u) {
      heat(a + (b - a) * (f32(i) / f32(n)) + (c - a) * (f32(j) / f32(n)), amount);
    }
  }
}`;

/**
 * Velocity carried by itself, then pushed: hot gas rises, turbulence swirls it, wind bends it.
 * The last frame's gas it reads is copied on for advectGas to carry.
 */
const advectVelocity = common + `
@compute @workgroup_size(4, 4, 4)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  if outside(id) { return; }
  let c = vec3<i32>(id);
  let dt = step_time();
  let uvw = (vec3<f32>(c) + 0.5) / vec3<f32>(DIMS);
  var v = textureSampleLevel(velocity, bilinear, uvw - travel(textureLoad(velocity, c, 0).xyz, dt), 0.0).xyz;
  let dye = textureLoad(gas, c, 0);
  textureStore(gasCopy, c, dye);
  let heat = dye.g;
  v.y += (heat * uniforms.buoyancy - dye.r * 0.4) * dt;
  // The swirl is scaled by the heat: a cold cell skips its noise.
  if heat != 0.0 {
    let q = centre(c) * 2.6 + vec3<f32>(0.0, -time() * 1.4, time() * 0.3);
    let swirl = vec3<f32>(noise(q), noise(q + vec3<f32>(31.4, 7.1, 2.7)), noise(q + vec3<f32>(-5.2, 19.3, 11.9))) - 0.5;
    v += swirl * uniforms.turbulence * min(heat, 1.5) * dt;
  }
  v += uniforms.wind * min(heat + dye.r, 1.0) * dt;
  v *= max(1.0 - 0.5 * dt, 0.0);
  let walls = min(vec3<f32>(c), vec3<f32>(DIMS - 1 - c));
  v *= smoothstep(0.0, 3.0, min(walls.x, min(walls.y, walls.z)));
  textureStore(next, c, vec4<f32>(v, 0.0));
}`;

const divergence = common + `
@compute @workgroup_size(4, 4, 4)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  if outside(id) { return; }
  let c = vec3<i32>(id);
  let dx = textureLoad(velocity, at(c + vec3<i32>(1, 0, 0)), 0).x - textureLoad(velocity, at(c - vec3<i32>(1, 0, 0)), 0).x;
  let dy = textureLoad(velocity, at(c + vec3<i32>(0, 1, 0)), 0).y - textureLoad(velocity, at(c - vec3<i32>(0, 1, 0)), 0).y;
  let dz = textureLoad(velocity, at(c + vec3<i32>(0, 0, 1)), 0).z - textureLoad(velocity, at(c - vec3<i32>(0, 0, 1)), 0).z;
  textureStore(next, c, vec4<f32>((dx + dy + dz) / (2.0 * H), 0.0, 0.0, 0.0));
}`;

/** One Jacobi step of the pressure that cancels the divergence. */
const jacobi = common + `
@compute @workgroup_size(4, 4, 4)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  if outside(id) { return; }
  let c = vec3<i32>(id);
  var sum = 0.0;
  for (var axis = 0; axis < 3; axis++) {
    var offset = vec3<i32>(0);
    offset[axis] = 1;
    sum += textureLoad(pressure, at(c + offset), 0).r + textureLoad(pressure, at(c - offset), 0).r;
  }
  textureStore(next, c, vec4<f32>((sum - H * H * textureLoad(spread, c, 0).r) / 6.0, 0.0, 0.0, 0.0));
}`;

const project = common + `
@compute @workgroup_size(4, 4, 4)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  if outside(id) { return; }
  let c = vec3<i32>(id);
  var gradient = vec3<f32>(0.0);
  for (var axis = 0; axis < 3; axis++) {
    var offset = vec3<i32>(0);
    offset[axis] = 1;
    gradient[axis] = textureLoad(pressure, at(c + offset), 0).r - textureLoad(pressure, at(c - offset), 0).r;
  }
  var v = textureLoad(velocity, c, 0).xyz - gradient / (2.0 * H);
  if c.y == 0 { v.y = max(v.y, 0.0); }
  textureStore(next, c, vec4<f32>(v, 0.0));
}`;

/**
 * Smoke (r), heat (g) and age (b) carried by the flow, cooling and thinning, fed where the fox is.
 * The cells the box could draw are bounded for it, in whole workgroups (4x4x4 cells): those with
 * smoke (bounds 0-5) and those that glow (6-11), per axis the largest of DIMS - cell (0-2, 6-8)
 * and of cell + 1 (3-5, 9-11), 0 when there are none.
 */
const advectGas = common + `
var<workgroup> seen: array<u32, 64>;

@compute @workgroup_size(4, 4, 4)
fn main(
  @builtin(global_invocation_id) id: vec3<u32>,
  @builtin(workgroup_id) group: vec3<u32>,
  @builtin(local_invocation_index) local: u32,
) {
  var flags = 0u;
  if !outside(id) {
    let c = vec3<i32>(id);
    let dt = step_time();
    let uvw = (vec3<f32>(c) + 0.5) / vec3<f32>(DIMS);
    let back = uvw - travel(textureLoad(velocity, c, 0).xyz, dt);
    let dye = textureSampleLevel(gas, bilinear, back, 0.0);
    var smoke = dye.r * max(1.0 - uniforms.dissipation * dt, 0.0);
    var heat = dye.g * max(1.0 - uniforms.cooling * dt, 0.0);
    var age = textureLoad(gas, at(vec3<i32>(floor(back * vec3<f32>(DIMS)))), 0).b + dt;
    let cell = index(c);
    let deposit = atomicLoad(&burning[cell]);
    if deposit != 0u { atomicStore(&burning[cell], 0u); }
    let hits = f32(deposit) / ${DEPOSIT}.0;
    if hits > 0.0 {
      let flicker = noise(centre(c) * 9.0 + vec3<f32>(0.0, -time() * 2.5, time() * 0.7)) * 0.85 + 0.15;
      let added = hits * flicker * uniforms.emit * dt;
      smoke += added;
      heat = min(heat + added * uniforms.heat, 4.0);
      age = mix(age, 0.0, min(added / max(smoke, 0.001), 1.0));
    }
    if smoke <= 0.01 { age = 0.0; }
    textureStore(next, c, vec4<f32>(smoke, heat, age, 1.0));
    // A filtered sample above a level has a cell above it among its 8: 3/4 of the level leaves
    // room for the filter's and half floats' rounding.
    flags = select(0u, 1u, smoke > ${VISIBLE * 0.75}) | select(0u, 2u, heat > ${GLOW * 0.75});
  }
  seen[local] = flags;
  workgroupBarrier();
  if local < 12u {
    var found = 0u;
    for (var i = 0u; i < 64u; i++) { found |= seen[i]; }
    if (found & (1u + local / 6u)) != 0u {
      var below = vec3<u32>(DIMS) - group * 4u;
      var above = group * 4u + 4u;
      atomicMax(&bounds[local], select(below[local % 3u], above[local % 3u], local % 6u >= 3u));
    }
  }
}`;

/** What the boxes marching the volume share. */
export const box = common + `
/** Where the camera's ray through this fragment enters and leaves the volume. */
fn ends(in: VertexOutput) -> vec2<f32> {
  let eye = camera_position();
  let dir = normalize(in.world_position.xyz - eye);
  let a = (ORIGIN - eye) / dir;
  let b = (ORIGIN + H * vec3<f32>(DIMS) - eye) / dir;
  return vec2<f32>(max(max(max(min(a.x, b.x), min(a.y, b.y)), min(a.z, b.z)), 0.0), min(min(max(a.x, b.x), max(a.y, b.y)), max(a.z, b.z)));
}

/** ends, for a box drawn on both sides: the ray is marched once, from the side it enters by, or
 *  the side it leaves by when the entry is not drawn (a camera inside the volume, or nearer its
 *  entry than the camera's near plane); the other fragment is discarded. */
fn crossing(in: VertexOutput) -> vec2<f32> {
  let eye = camera_position();
  let dir = normalize(in.world_position.xyz - eye);
  let span = ends(in);
  let near = span.x;
  let far = span.y;
  let entry = world_to_clip(eye + dir * near);
  let face = select(far, near, entry.z <= entry.w);
  if abs(distance(in.world_position.xyz, eye) - face) > 0.001 * max(face, 1.0) + 0.002 { discard; }
  return vec2<f32>(near, far);
}

/** Where the ray enters and leaves the box of advectGas's bounds from first on (0: smoke, 6: glow),
 *  widened by a cell: the half a sample's filter reaches and a half to spare. */
fn reach(first: u32, eye: vec3<f32>, dir: vec3<f32>) -> vec2<f32> {
  let low = ORIGIN + (vec3<f32>(DIMS) - vec3<f32>(f32(bounds[first]), f32(bounds[first + 1u]), f32(bounds[first + 2u])) - 1.0) * H;
  let high = ORIGIN + (vec3<f32>(f32(bounds[first + 3u]), f32(bounds[first + 4u]), f32(bounds[first + 5u])) + 1.0) * H;
  let a = (low - eye) / dir;
  let b = (high - eye) / dir;
  return vec2<f32>(max(max(min(a.x, b.x), min(a.y, b.y)), min(a.z, b.z)), min(min(max(a.x, b.x), max(a.y, b.y)), max(a.z, b.z)));
}

/** Samples along a ray across the whole volume. */
const STEPS = 72;
`;

/** The box marches the camera's ray through the volume, adding the light of its heat. */
const march = box + `
fn ramp(t: f32) -> vec3<f32> {
  var color = mix(vec3<f32>(0.0), vec3<f32>(1.0, 0.0, 0.0), smoothstep(${GLOW}, 0.35, t));
  color = mix(color, vec3<f32>(1.0, 0.171, 0.0015), smoothstep(0.35, 0.65, t));
  return mix(color, vec3<f32>(1.0, 0.79, 0.262), smoothstep(0.65, 1.0, t));
}

fn fragment(in: VertexOutput) -> vec4<f32> {
  let size = H * vec3<f32>(DIMS);
  let eye = camera_position();
  let dir = normalize(in.world_position.xyz - eye);
  let ends = crossing(in);
  let near = ends.x;
  let far = ends.y;
  let steps = STEPS;
  let span = (far - near) / f32(steps);
  let jitter = fract(sin(dot(in.position.xy, vec2<f32>(12.9898, 78.233))) * 43758.5453);
  // Only the steps that can change the light sample: from the first that can see smoke to the
  // last that can see it glow (after it, nothing adds light), and a step more on either side.
  var first = 1.0;
  var last = 0.0;
  if bounds[3] != 0u && bounds[9] != 0u {
    let smoky = reach(0u, eye, dir);
    let glowing = reach(6u, eye, dir);
    first = ceil((smoky.x - near) / span - jitter) - 1.0;
    last = floor((min(smoky.y, glowing.y) - near) / span - jitter) + 1.0;
  }
  let start = eye + dir * (near + span * jitter);
  // Behind the last step that glows nothing adds light, so that step is looked for from the back,
  // without the noise. Those positions are figured from the start rather than stepped to, a
  // rounding off the march's, so it looks for half the glow.
  if last > f32(steps - 1) { last = f32(steps - 1); }
  while last >= max(first, 0.0) {
    let q = start + dir * span * last;
    if textureSampleLevel(gas, bilinear, (q - ORIGIN) / size, 0.0).g > ${GLOW / 2} { break; }
    last -= 1.0;
  }
  var p = start;
  var light = vec3<f32>(0.0);
  var through = 1.0;
  for (var i = 0; i < steps; i++) {
    if f32(i) > last { break; }
    if f32(i) >= first {
      let dye = textureSampleLevel(gas, bilinear, (p - ORIGIN) / size, 0.0);
      if dye.r > ${VISIBLE} {
        let detail = noise(p * 5.5 + vec3<f32>(0.0, -dye.b * 0.8 - time() * 0.6, 0.0)) * 0.35 + 0.85;
        let smoke = dye.r * detail;
        let heat = max(dye.g, 0.0);
        let fire = ramp(clamp(heat, 0.0, 1.0)) * pow(heat, uniforms.spread) * uniforms.intensity;
        light += through * fire * (smoke + 0.15) * span;
        through *= exp(-smoke * uniforms.absorb * span);
      }
    }
    // Advanced over skipped steps too: each sample lands exactly where stepping through all of
    // them puts it.
    p += dir * span;
  }
  return vec4<f32>(light, 1.0);
}`;

export const linear = { sampler: "linear" } as const;
export const read = (texture: string) => ({ texture });
const write = (texture: string) => ({ texture, access: "write" }) as const;

/** The skin's triangles feeding a simulation, and the flow: `wind` its z (m/s). */
export interface Feed { triangles: number; points: string; indices: string; emit: number; wind: number }

/** How a simulation's gas moves and fades. */
export interface Flow { buoyancy: number; turbulence: number; heat: number; cooling: number; dissipation: number }

/**
 * A simulation's resources and passes, in the order each frame runs them, named after `name`
 * (`${name}Gas`, `${name}Bounds`: what its box binds). Each frame's gas goes into its GasB, which
 * the box draws; the next frame's advectVelocity copies it into GasA, which advectGas carries.
 */
export function simulation(name: string, feed: Feed, flow: Flow, report: (event: { message: string }) => void) {
  const id = (part: string) => name + part;
  const cells = [DIMS[0], DIMS[1], DIMS[2]];
  const bounds = (type: string) => ({ buffer: id("Bounds"), access: "read_write", type }) as const;
  const burning = { buffer: id("Burning"), access: "read_write", type: "array<atomic<u32>>" } as const;
  const jacobiPasses = Array.from({ length: JACOBI_STEPS }, (_, step) => {
    const [from, to] = step % 2 === 0 ? [id("PressureA"), id("PressureB")] : [id("PressureB"), id("PressureA")];
    return <compute onError={report} key={`jacobi${step}`} code={jacobi} workgroups={GRID}
      bindings={{ pressure: read(from), spread: read(id("Divergence")), next: write(to) }} />;
  });
  return [
    <texture onError={report} key="velocityA" name={id("VelocityA")} size={cells} />,
    <texture onError={report} key="velocityB" name={id("VelocityB")} size={cells} />,
    <texture onError={report} key="gasA" name={id("GasA")} size={cells} />,
    <texture onError={report} key="gasB" name={id("GasB")} size={cells} />,
    <texture onError={report} key="divergence" name={id("Divergence")} size={cells} format="r32float" />,
    <texture onError={report} key="pressureA" name={id("PressureA")} size={cells} format="r32float" />,
    <texture onError={report} key="pressureB" name={id("PressureB")} size={cells} format="r32float" />,
    <buffer onError={report} key="burning" name={id("Burning")} size={CELLS * 4} dataType="u32" />,
    <buffer onError={report} key="gasBounds" name={id("Bounds")} size={12 * 4} dataType="u32" />,
    <compute onError={report} key="splat" code={splat} workgroups={feed.triangles}
      bindings={{
        points: { buffer: feed.points, type: "array<vec4<f32>>" },
        triangles: { buffer: feed.indices, type: "array<u32>" },
        burning,
        bounds: bounds("array<u32>"),
      }} />,
    <compute onError={report} key="advectVelocity" code={advectVelocity} workgroups={GRID}
      uniforms={{ buoyancy: flow.buoyancy, turbulence: flow.turbulence, wind: [0, 0, feed.wind] }}
      bindings={{ velocity: read(id("VelocityA")), gas: read(id("GasB")), bilinear: linear, next: write(id("VelocityB")), gasCopy: write(id("GasA")) }} />,
    <compute onError={report} key="divergencePass" code={divergence} workgroups={GRID}
      bindings={{ velocity: read(id("VelocityB")), next: write(id("Divergence")) }} />,
    ...jacobiPasses,
    <compute onError={report} key="project" code={project} workgroups={GRID}
      bindings={{ velocity: read(id("VelocityB")), pressure: read(id(JACOBI_STEPS % 2 === 0 ? "PressureA" : "PressureB")), next: write(id("VelocityA")) }} />,
    <compute onError={report} key="advectGas" code={advectGas} workgroups={GRID}
      uniforms={{ emit: feed.emit, heat: flow.heat, cooling: flow.cooling, dissipation: flow.dissipation }}
      bindings={{ gas: read(id("GasA")), velocity: read(id("VelocityA")), bilinear: linear,
        burning, next: write(id("GasB")), bounds: bounds("array<atomic<u32>>") }} />,
  ];
}

/** Where the volume's box stands. */
export const volumeBox = { geometry: { type: "box", size: SIZE }, position: CENTER } as const;

const fireFlow: Flow = { buoyancy: 6.5, turbulence: 26, heat: 1.6, cooling: 2, dissipation: 1.4 };
const fireReport = ({ message }: { message: string }) => console.error(`fire: ${message}`);

/** The fire's simulation and the box drawing it. */
export const FireVolume = memo(function FireVolume(props: Feed & { intensity: number }) {
  return <>{[
    ...simulation("fire", props, fireFlow, fireReport),
    <mesh onError={fireReport} key="volume" {...volumeBox}
      material={{ blend: "additive", side: "double", shader: { code: march,
        uniforms: { intensity: props.intensity, spread: 2, absorb: 2.5 },
        bindings: { gas: read("fireGasB"), bilinear: linear, bounds: { buffer: "fireBounds", type: "array<u32>" } } } }} />,
  ]}</>;
});
