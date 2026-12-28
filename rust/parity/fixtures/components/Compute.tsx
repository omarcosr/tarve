import { Compute, Scene } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Compute", {
  base: () => <Scene><Compute code="@compute @workgroup_size(1) fn main() {}" /></Scene>,
  scenarios: {
    entity: () => <Scene id="world" background="#101010" style={{ width: 300, height: 200 }}><Compute code="@compute @workgroup_size(1) fn step() {}" entry="step" workgroups={[2, 1, 1]} uniforms={{ time: 0.5 }} onError={() => {}} /></Scene>,
  },
});
