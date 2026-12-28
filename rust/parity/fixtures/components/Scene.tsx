import { Camera, Compute, GpuBuffer, GpuTexture, Group, Instances, Light, Mesh, Model, Scene } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Scene", {
  base: () => <Scene><Mesh geometry={{ type: "box" }} /></Scene>,
  scenarios: {
    // go/parity/fixtures.tsx scene.
    world: () => (
      <Scene id="world" background="#101010" ambient={{ color: "#ffffff", intensity: 0.3 }} bloom msaa={4} tonemapping style={{ width: 300, height: 200 }} onClick={() => {}}>
        <Camera position={[0, 1, 5]} fov={50} />
        <Light type="directional" rotation={[-45, 0, 0]} intensity={2} />
        <Group id="g" position={[1, 0, 0]}>
          <Mesh id="box" geometry={{ type: "box" }} material={{ color: "#ff0000" }} onClick={() => {}} />
        </Group>
        <Model id="duck" src="https://example.com/duck.glb" position={[0, 0, -1]} vertices="verts" onLoad={() => {}} />
        <Instances id="stars" geometry={{ type: "box" }} instances={[0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 0, 0, 0, 0.5]} billboard onClick={() => {}} />
        <GpuBuffer name="verts" data={[1, 2, 3]} />
        <GpuTexture name="field" size={[8, 8]} format="r32float" />
        <Compute code="@compute @workgroup_size(1) fn main() {}" workgroups={[1, 1, 1]} />
      </Scene>
    ),
  },
});
