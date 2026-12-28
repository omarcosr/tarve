import { GpuBuffer, Scene } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("GpuBuffer", {
  base: () => <Scene><GpuBuffer name="verts" data={[1, 2, 3]} /></Scene>,
  scenarios: {
    entity: () => <Scene id="world" background="#101010" style={{ width: 300, height: 200 }}><GpuBuffer name="verts" data={[1, 2, 3, 4]} dataType="u32" /></Scene>,
  },
});
