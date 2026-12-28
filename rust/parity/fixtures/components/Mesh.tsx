import { Mesh, Scene } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Mesh", {
  base: () => <Scene><Mesh geometry={{ type: "box" }} /></Scene>,
  sweep: { samples: { children: { markup: '<Mesh geometry={{ type: "box" }} />' } } },
  scenarios: {
    entity: () => <Scene id="world" background="#101010" style={{ width: 300, height: 200 }}><Mesh id="m" geometry={{ type: "torus", radius: 1, tube: 0.3 }} material={{ color: "#00ff00", roughness: 0.2, emissive: "#001100" }} position={[0, 1, 0]} onClick={() => {}} onPointerEnter={() => {}} onPointerLeave={() => {}} /></Scene>,
  },
});
