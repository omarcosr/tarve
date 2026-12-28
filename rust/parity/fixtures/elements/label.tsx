import { Column } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("label", {
  base: () => <label>label</label>,
  sweep: { skip: { htmlFor: "needs a labelable control by that id, which no instance of the sweep holds; the associated scenario renders it" } },
  scenarios: {
    associated: () => (
      <Column gap={4}>
        <label htmlFor="n">Name</label>
        <input id="n" />
        <label required>Required <input placeholder="nested" /></label>
        <label disabled style={{ color: "#999999" }}>Disabled</label>
      </Column>
    ),
  },
});
