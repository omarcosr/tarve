import { darkTheme, Window } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("tspan", {
  base: () => <svg viewBox="0 0 40 40" width={80} height={80}><text x={2} y={20}>a<tspan>b</tspan></text></svg>,
  scenarios: {
    // go/parity/fixtures.tsx svgtext.
    text: () => (
      <Window title="svgtext" width={800} height={600} theme={darkTheme}>
        <svg id="label" viewBox="0 0 40 20" size={40} fill="currentColor" stroke="none">
          <path d="M0 18 L40 18" id="p" />
          <text x={20} y={15} textAnchor="middle" fontFamily="Arial" letterSpacing={1}>{"A&B<"}<tspan fontWeight={700} dy={-2}>!</tspan></text>
          <text fontSize={6} fontStyle="italic"><textPath href="#p" startOffset="50%" method="stretch" side="left">x</textPath></text>
        </svg>
      </Window>
    ),
  },
});
