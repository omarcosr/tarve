import { Column } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("p", {
  base: () => <p>sweep</p>,
  scenarios: {
    text: () => (
      <Column gap={4}>
        <p>Plain <strong>bold <em>both</em></strong> and <a href="https://example.com">a link</a>,   spaced   words <code>code()</code> x<sup>2</sup></p>
        <p style={{ textAlign: "center", color: "#334155", hover: { color: "#000000" }, md: { fontSize: 30 } }} size={20} weight={600}>Styled</p>
        <p style={{ textDirection: "rtl" }}>שלום world</p>
        <p style={{ whiteSpace: "pre-line", textTransform: "uppercase" }}>{"two\nlines"}</p>
      </Column>
    ),
    // go/parity/fixtures.tsx html: headings, paragraphs and inline elements at block level, images.
    html: () => (
      <Column>
        <h1>Title</h1>
        <h3 style={{ color: "#333333" }}>Sub</h3>
        <p>Paragraph text</p>
        <span>a span</span>
        <strong>loose strong</strong>
        <img src="https://example.com/a.png" style={{ width: 40, height: 40, objectFit: "contain" }} />
        <img src="https://example.com/spinner.gif" paused style={{ width: 24, height: 24 }} />
      </Column>
    ),
  },
});
