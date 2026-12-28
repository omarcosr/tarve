import { Instances, Scene } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Instances", {
  base: () => <Scene><Instances geometry={{ type: "box" }} instances={[0, 0, 0, 0, 0, 0, 1]} /></Scene>,
  sweep: { samples: { children: { markup: '<Mesh geometry={{ type: "box" }} />' } } },
  scenarios: {
    entity: () => <Scene id="world" background="#101010" style={{ width: 300, height: 200 }}><Instances id="stars" geometry={{ type: "box" }} instances={[0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 0, 0, 0, 0.5]} material={{ color: "#ffffff" }} billboard onClick={() => {}} /></Scene>,
  },
});
