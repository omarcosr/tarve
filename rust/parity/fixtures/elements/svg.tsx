import { Row } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("svg", {
  base: () => <svg viewBox="0 0 10 10"><path d="M0 0 L10 10" /></svg>,
  sweep: { samples: { viewBox: "0 0 24 24" } },
  scenarios: {
    shapes: () => (
      <Row gap={8}>
        <svg viewBox="0 0 40 20" size={40} fill="currentColor" stroke="none" color="#2563eb">
          <path d="M0 18 L40 18" id="p" />
          <text x={20} y={15} textAnchor="middle" fontFamily="Arial" letterSpacing={1}>{"A&B<"}<tspan fontWeight={700}>!</tspan></text>
          <text fontSize={6}><textPath href="#p" startOffset="50%">x</textPath></text>
        </svg>
        <svg width={24} height={24} viewBox={[0, 0, 24, 24]} stroke="#000000" strokeWidth={2} strokeLinecap="round" strokeLinejoin="round" fill="none" nodes={[["circle", { cx: 12, cy: 12, r: 10 }], ["path", { d: "M8 12h8" }]]} />
      </Row>
    ),
  },
});
