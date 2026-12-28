import { Model, Scene } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Model", {
  base: () => <Scene><Model src="https://example.com/duck.glb" /></Scene>,
  sweep: { samples: { children: { markup: '<Mesh geometry={{ type: "box" }} />' } } },
  scenarios: {
    entity: () => <Scene id="world" background="#101010" style={{ width: 300, height: 200 }}><Model id="duck" src="https://example.com/duck.glb" animation={{ clip: "walk", loop: true, speed: 2 }} material={{ color: "#ffff00" }} onLoad={() => {}} onError={() => {}} /></Scene>,
  },
});
