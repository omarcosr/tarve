import { Column } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("h5", {
  base: () => <h5>sweep</h5>,
  scenarios: {
    text: () => (
      <Column gap={4}>
        <h5>Plain <strong>bold <em>both</em></strong> and <a href="https://example.com">a link</a>,   spaced   words <code>code()</code> x<sup>2</sup></h5>
        <h5 style={{ textAlign: "center", color: "#334155", hover: { color: "#000000" }, md: { fontSize: 30 } }} size={20} weight={600}>Styled</h5>
        <h5 style={{ textDirection: "rtl" }}>שלום world</h5>
        <h5 style={{ whiteSpace: "pre-line", textTransform: "uppercase" }}>{"two\nlines"}</h5>
      </Column>
    ),
  },
});
