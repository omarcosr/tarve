import { Polyline, Svg } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Polyline", {
  base: () => <Svg viewBox="0 0 40 40" size={40}><Polyline points="0,0 20,40 40,0" /></Svg>,
  scenarios: {
    painted: () => <Svg viewBox="0 0 40 40" size={80} stroke="#000000" fill="#ff0000"><Polyline points="0,0 20,40 40,0" fill="#00ff00" stroke="#0000ff" strokeWidth={2} opacity={0.5} /></Svg>,
  },
});
