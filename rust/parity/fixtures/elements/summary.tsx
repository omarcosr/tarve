import { Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("summary", {
  base: () => <details><summary>more</summary>body</details>,
  scenarios: {
    styled: () => <details open><summary style={{ fontWeight: 700, color: "#2563eb" }}>Styled <em>summary</em></summary><Text>body</Text></details>,
  },
});
