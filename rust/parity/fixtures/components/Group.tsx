import { Group, Mesh, Scene } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Group", {
  base: () => <Scene><Group><Mesh geometry={{ type: "box" }} /></Group></Scene>,
  scenarios: {
    entity: () => <Scene id="world" background="#101010" style={{ width: 300, height: 200 }}><Group id="g" position={[1, 0, 0]} rotation={[0, 45, 0]} scale={2} spin={[0, 10, 0]} transition={{ duration: 300 }} visible><Mesh geometry={{ type: "sphere", radius: 0.5 }} /></Group></Scene>,
  },
});
