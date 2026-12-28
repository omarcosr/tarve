import { Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("figcaption", {
  base: () => <figcaption>box</figcaption>,
  scenarios: {
    layout: () => (
      <figcaption id="x" style={{ display: "flex", gap: 8, padding: 12, background: "#f4f4f5", radius: 6, hover: { background: "#e4e4e7" }, focus: { outlineWidth: 2 } }} aria-label="Region">
        <Text>first</Text>
        <span>second</span>
        <figcaption gap={4} padding={4} flex={1} align="center" justify="end"><Text>nested</Text></figcaption>
      </figcaption>
    ),
  },
});
