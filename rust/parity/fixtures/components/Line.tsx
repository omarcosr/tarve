import { Line, Svg } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Line", {
  base: () => <Svg viewBox="0 0 40 40" size={40}><Line x1={0} y1={0} x2={40} y2={40} /></Svg>,
  scenarios: {
    painted: () => <Svg viewBox="0 0 40 40" size={80} stroke="#000000" fill="#ff0000"><Line x1={0} y1={0} x2={40} y2={40} fill="#00ff00" stroke="#0000ff" strokeWidth={2} opacity={0.5} /></Svg>,
  },
});
