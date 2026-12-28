import { fixture } from "../../lib/fixture";

export default fixture("instances", {
  base: () => <scene><instances geometry={{ type: "box" }} instances={[0, 0, 0, 0, 0, 0, 1]} /></scene>,
  sweep: { samples: { children: { markup: '<mesh geometry={{ type: "box" }} />' } } },
  scenarios: {
    // go/parity/fixtures.tsx scene, as elements.
    world: () => (
      <scene id="world" background="#101010" ambient={{ color: "#ffffff", intensity: 0.2 }} style={{ width: 300, height: 200 }}>
        <camera position={[0, 1, 5]} fov={50} lookAt={[0, 0, 0]} orbit={{ autoRotate: 1 }} />
        <light type="directional" rotation={[-45, 0, 0]} intensity={2} />
        <group id="g" position={[1, 0, 0]} transition={{ duration: 300 }}>
          <mesh id="box" geometry={{ type: "box", size: [1, 2, 1] }} material={{ color: "#ff0000", metallic: 0.5 }} onClick={() => {}} />
        </group>
        <model id="duck" src="https://example.com/duck.glb" position={[0, 0, -1]} vertices="verts" animation={{ clip: 0, loop: true }} onLoad={() => {}} />
        <instances id="stars" geometry={{ type: "box" }} instances={[0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 0, 0, 0, 0.5]} billboard onClick={() => {}} />
        <buffer name="verts" data={[1, 2, 3]} />
        <texture name="field" size={[8, 8]} format="r32float" />
        <compute code="@compute @workgroup_size(1) fn main() {}" workgroups={[1, 1, 1]} bindings={{ field: { texture: "field", access: "write" } }} uniforms={{ time: 1 }} />
      </scene>
    ),
  },
});
