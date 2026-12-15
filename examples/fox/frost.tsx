// The ice fox: its body ice in the app's own WGSL, and a freezing mist the fire's simulation
// (fire.tsx) breathes off its skin, the cold sinking down its legs and spreading over the ground.
import { memo } from "@tarve/core";
import { box, common, linear, read, simulation, volumeBox, VISIBLE, type Feed, type Flow } from "./fire";

const frostFlow: Flow = { buoyancy: -2.5, turbulence: 7, heat: 1, cooling: 0.5, dissipation: 1.8 };

/**
 * The box marches the camera's ray through the mist, blending its colour over what is behind.
 * Drawn by its back faces only, it is depth-tested where the ray leaves: a solid fox in front
 * hides the mist on its rays, as it would the mist behind it, and none is left around it.
 */
const march = box + `
fn fragment(in: VertexOutput) -> vec4<f32> {
  let size = H * vec3<f32>(DIMS);
  let eye = camera_position();
  let dir = normalize(in.world_position.xyz - eye);
  let crossed = ends(in);
  let near = crossed.x;
  let span = (crossed.y - near) / f32(STEPS);
  if bounds[3] == 0u { discard; }
  let jitter = fract(sin(dot(in.position.xy, vec2<f32>(12.9898, 78.233))) * 43758.5453);
  let misty = reach(0u, eye, dir);
  let first = max(ceil((misty.x - near) / span - jitter) - 1.0, 0.0);
  let last = min(floor((misty.y - near) / span - jitter) + 1.0, f32(STEPS - 1));
  var p = eye + dir * (near + span * (jitter + first));
  var color = vec3<f32>(0.0);
  var through = 1.0;
  for (var i = first; i <= last; i += 1.0) {
    let uvw = (p - ORIGIN) / size;
    let dye = textureSampleLevel(gas, bilinear, uvw, 0.0);
    if dye.r > ${VISIBLE} {
      // Thinned towards the volume's sides and top, where it would show the box's edges.
      let edge = min(min(uvw.x, 1.0 - uvw.x) * f32(DIMS.x), min(min(uvw.z, 1.0 - uvw.z) * f32(DIMS.z), (1.0 - uvw.y) * f32(DIMS.y)));
      let detail = noise(p * 4.0 + vec3<f32>(time() * 0.2, -dye.b * 0.3, 0.0)) * 0.6 + 0.7;
      let density = dye.r * detail * smoothstep(0.0, 14.0, edge) * uniforms.density;
      let tint = mix(uniforms.thin, uniforms.dense, clamp(density * 0.5, 0.0, 1.0));
      let alpha = 1.0 - exp(-density * span);
      color += through * alpha * tint;
      through *= 1.0 - alpha;
      if through < 0.003 { break; }
    }
    p += dir * span;
  }
  let alpha = 1.0 - through;
  if alpha < 0.002 { discard; }
  return vec4<f32>(color / alpha, alpha);
}`;

const report = ({ message }: { message: string }) => console.error(`frost: ${message}`);

/** The mist's simulation and the box drawing it. The cold air is heavy: the wind bends it half as much. */
export const FrostVolume = memo(function FrostVolume(props: Feed) {
  return <>{[
    ...simulation("frost", { ...props, wind: props.wind / 2 }, frostFlow, report),
    <mesh onError={report} key="volume" {...volumeBox}
      material={{ blend: "alpha", side: "back", shader: { code: march,
        uniforms: { density: 3, thin: [0.78, 0.9, 1], dense: [0.5, 0.68, 0.9] },
        bindings: { gas: read("frostGasB"), bilinear: linear, bounds: { buffer: "frostBounds", type: "array<u32>" } } } }} />,
  ]}</>;
});

/**
 * The fox's body as ice: deep blue where it faces the light least, bright at its edges, frosted and
 * cracked along its skin (its UVs, so they move with it), glinting as the view turns. `clear`
 * (0 or 1) lets what is behind show through all but its edges, cracks and glints.
 */
const ice = common + `
fn fragment(in: VertexOutput) -> vec4<f32> {
  let n = normalize(in.world_normal);
  let v = normalize(camera_position() - in.world_position.xyz);
  let rim = pow(1.0 - clamp(dot(n, v), 0.0, 1.0), 3.0);
  let key = normalize(vec3<f32>(-0.4, 0.9, 0.35));
  let lit = dot(n, key) * 0.5 + 0.5;
  let glint = pow(max(dot(n, normalize(key + v)), 0.0), 90.0);
  let q = vec3<f32>(in.uv * 18.0, 0.0);
  let frost = noise(q * 2.7);
  let crack = pow(1.0 - abs(noise(q) * 2.0 - 1.0), 10.0);
  let cell = floor(q * 6.0);
  let spot = 1.0 - smoothstep(0.0, 0.3, length(fract(q.xy * 6.0) - 0.5));
  let sparkle = step(0.93, hash(cell)) * spot * pow(max(sin(dot(v, vec3<f32>(9.1, 13.7, 7.3)) + hash(cell + 3.1) * 6.2832), 0.0), 24.0);
  var color = mix(uniforms.deep, uniforms.body, lit * 0.75 + frost * 0.25);
  color += uniforms.edge * crack * 0.6;
  color = mix(color, uniforms.edge, rim);
  color += vec3<f32>(glint * 1.5 + sparkle * 4.0);
  let alpha = mix(1.0, clamp(0.3 + rim * 0.65 + crack * 0.3 + glint, 0.0, 1.0), uniforms.clear);
  return vec4<f32>(color, alpha);
}`;

const iceShader = (clear: number) => ({
  code: ice, uniforms: { clear, deep: [0.02, 0.09, 0.2], body: [0.2, 0.55, 0.85], edge: [0.8, 0.95, 1.1] },
});

/** The body's material for each look. */
export const iceMaterial = {
  solid: { shader: iceShader(0) },
  clear: { blend: "alpha", shader: iceShader(1) },
} as const;
