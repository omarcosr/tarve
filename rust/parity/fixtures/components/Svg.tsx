import { Circle, Path, Row, Svg } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Svg", {
  base: () => <Svg viewBox="0 0 10 10"><Path d="M0 0 L10 10" /></Svg>,
  sweep: { samples: { viewBox: "0 0 24 24" } },
  scenarios: {
    shapes: () => (
      <Row gap={8}>
        <Svg id="label" size={40} viewBox="0 0 40 20" fill="currentColor" stroke="none" color="#2563eb">
          <Path d="M0 18 L40 18" />
          <Circle cx={20} cy={10} r={4} />
        </Svg>
        <Svg width={24} height={24} viewBox="0 0 24 24" stroke="#000000" strokeWidth={2} strokeLinecap="round" strokeLinejoin="round" fill="none" nodes={[["circle", { cx: 12, cy: 12, r: 10 }], ["path", { d: "M8 12h8" }]]} />
      </Row>
    ),
  },
});
