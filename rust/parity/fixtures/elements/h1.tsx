import { Column } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("h1", {
  base: () => <h1>sweep</h1>,
  scenarios: {
    text: () => (
      <Column gap={4}>
        <h1>Plain <strong>bold <em>both</em></strong> and <a href="https://example.com">a link</a>,   spaced   words <code>code()</code> x<sup>2</sup></h1>
        <h1 style={{ textAlign: "center", color: "#334155", hover: { color: "#000000" }, md: { fontSize: 30 } }} size={20} weight={600}>Styled</h1>
        <h1 style={{ textDirection: "rtl" }}>שלום world</h1>
        <h1 style={{ whiteSpace: "pre-line", textTransform: "uppercase" }}>{"two\nlines"}</h1>
      </Column>
    ),
  },
});
