import { Light, Scene } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Light", {
  base: () => <Scene><Light type="point" /></Scene>,
  sweep: { samples: { children: { markup: '<Mesh geometry={{ type: "box" }} />' } } },
  scenarios: {
    entity: () => <Scene id="world" background="#101010" style={{ width: 300, height: 200 }}><Light type="spot" position={[0, 4, 0]} color="#ffeecc" intensity={3} range={20} angle={30} shadows /></Scene>,
  },
});
