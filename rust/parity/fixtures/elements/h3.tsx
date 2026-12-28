import { Column } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("h3", {
  base: () => <h3>sweep</h3>,
  scenarios: {
    text: () => (
      <Column gap={4}>
        <h3>Plain <strong>bold <em>both</em></strong> and <a href="https://example.com">a link</a>,   spaced   words <code>code()</code> x<sup>2</sup></h3>
        <h3 style={{ textAlign: "center", color: "#334155", hover: { color: "#000000" }, md: { fontSize: 30 } }} size={20} weight={600}>Styled</h3>
        <h3 style={{ textDirection: "rtl" }}>שלום world</h3>
        <h3 style={{ whiteSpace: "pre-line", textTransform: "uppercase" }}>{"two\nlines"}</h3>
      </Column>
    ),
  },
});
