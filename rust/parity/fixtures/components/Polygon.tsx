import { Polygon, Svg } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Polygon", {
  base: () => <Svg viewBox="0 0 40 40" size={40}><Polygon points="0,40 20,0 40,40" /></Svg>,
  scenarios: {
    painted: () => <Svg viewBox="0 0 40 40" size={80} stroke="#000000" fill="#ff0000"><Polygon points="0,40 20,0 40,40" fill="#00ff00" stroke="#0000ff" strokeWidth={2} opacity={0.5} /></Svg>,
  },
});
