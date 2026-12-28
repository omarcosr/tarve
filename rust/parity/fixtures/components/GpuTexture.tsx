import { GpuTexture, Scene } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("GpuTexture", {
  base: () => <Scene><GpuTexture name="field" size={[8, 8]} /></Scene>,
  scenarios: {
    entity: () => <Scene id="world" background="#101010" style={{ width: 300, height: 200 }}><GpuTexture name="vol" size={[4, 4, 4]} dimension="3d" format="rgba8unorm" /></Scene>,
  },
});
