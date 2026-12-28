import { Chart } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Chart", {
  base: () => <Chart data={[{ label: "Mon", value: 3 }, { label: "Tue", value: 5 }, { label: "Wed", value: 2 }]} />,
  scenarios: {
    bars: () => <Chart id="bars" data={[{ label: "Mon", value: 3 }, { label: "Tue", value: 0, color: "#ff0000" }]} max={4} height={120} barWidth={20} showLabels showValues />,
  },
});
