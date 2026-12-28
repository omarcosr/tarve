import { Column } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("h4", {
  base: () => <h4>sweep</h4>,
  scenarios: {
    text: () => (
      <Column gap={4}>
        <h4>Plain <strong>bold <em>both</em></strong> and <a href="https://example.com">a link</a>,   spaced   words <code>code()</code> x<sup>2</sup></h4>
        <h4 style={{ textAlign: "center", color: "#334155", hover: { color: "#000000" }, md: { fontSize: 30 } }} size={20} weight={600}>Styled</h4>
        <h4 style={{ textDirection: "rtl" }}>שלום world</h4>
        <h4 style={{ whiteSpace: "pre-line", textTransform: "uppercase" }}>{"two\nlines"}</h4>
      </Column>
    ),
  },
});
