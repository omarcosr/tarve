import { Path, Svg } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Path", {
  base: () => <Svg viewBox="0 0 40 40" size={40}><Path d="M2 2 L38 38" /></Svg>,
  scenarios: {
    painted: () => <Svg viewBox="0 0 40 40" size={80} stroke="#000000" fill="#ff0000"><Path d="M2 2 L38 38" fill="#00ff00" stroke="#0000ff" strokeWidth={2} opacity={0.5} /></Svg>,
  },
});
