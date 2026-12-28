import { Camera, Scene } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Camera", {
  base: () => <Scene><Camera /></Scene>,
  sweep: { samples: { children: { markup: '<Mesh geometry={{ type: "box" }} />' } } },
  scenarios: {
    entity: () => <Scene id="world" background="#101010" style={{ width: 300, height: 200 }}><Camera position={[0, 1, 5]} fov={60} near={0.1} far={100} lookAt={[0, 0, 0]} projection="perspective" orbit={{ minDistance: 2, maxDistance: 10 }} /></Scene>,
  },
});
