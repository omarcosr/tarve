import { Column } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("h2", {
  base: () => <h2>sweep</h2>,
  scenarios: {
    text: () => (
      <Column gap={4}>
        <h2>Plain <strong>bold <em>both</em></strong> and <a href="https://example.com">a link</a>,   spaced   words <code>code()</code> x<sup>2</sup></h2>
        <h2 style={{ textAlign: "center", color: "#334155", hover: { color: "#000000" }, md: { fontSize: 30 } }} size={20} weight={600}>Styled</h2>
        <h2 style={{ textDirection: "rtl" }}>שלום world</h2>
        <h2 style={{ whiteSpace: "pre-line", textTransform: "uppercase" }}>{"two\nlines"}</h2>
      </Column>
    ),
  },
});
