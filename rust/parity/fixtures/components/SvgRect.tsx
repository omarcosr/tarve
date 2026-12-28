import { Svg, SvgRect } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("SvgRect", {
  base: () => <Svg viewBox="0 0 40 40" size={40}><SvgRect width={30} height={20} /></Svg>,
  scenarios: {
    painted: () => <Svg viewBox="0 0 40 40" size={80} stroke="#000000" fill="#ff0000"><SvgRect width={30} height={20} fill="#00ff00" stroke="#0000ff" strokeWidth={2} opacity={0.5} /></Svg>,
  },
});
