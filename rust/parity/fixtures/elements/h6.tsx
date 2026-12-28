import { Column } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("h6", {
  base: () => <h6>sweep</h6>,
  scenarios: {
    text: () => (
      <Column gap={4}>
        <h6>Plain <strong>bold <em>both</em></strong> and <a href="https://example.com">a link</a>,   spaced   words <code>code()</code> x<sup>2</sup></h6>
        <h6 style={{ textAlign: "center", color: "#334155", hover: { color: "#000000" }, md: { fontSize: 30 } }} size={20} weight={600}>Styled</h6>
        <h6 style={{ textDirection: "rtl" }}>שלום world</h6>
        <h6 style={{ whiteSpace: "pre-line", textTransform: "uppercase" }}>{"two\nlines"}</h6>
      </Column>
    ),
  },
});
