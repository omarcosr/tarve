import { Column } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("pre", {
  base: () => <pre>sweep</pre>,
  scenarios: {
    whitespace: () => (
      <Column gap={4}>
        <pre>{"  kept\n    spaces\ttab"}</pre>
        <pre style={{ fontSize: 12, background: "#f4f4f5", padding: 8 }}>line one{"\n"}<strong>bold</strong> line two</pre>
      </Column>
    ),
  },
});
