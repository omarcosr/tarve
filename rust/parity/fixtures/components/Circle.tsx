import { Circle, Svg } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Circle", {
  base: () => <Svg viewBox="0 0 40 40" size={40}><Circle cx={20} cy={20} r={10} /></Svg>,
  scenarios: {
    painted: () => <Svg viewBox="0 0 40 40" size={80} stroke="#000000" fill="#ff0000"><Circle cx={20} cy={20} r={10} fill="#00ff00" stroke="#0000ff" strokeWidth={2} opacity={0.5} /></Svg>,
  },
});
