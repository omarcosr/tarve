import { Column } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("ul", {
  base: () => <ul><li>item</li></ul>,
  scenarios: {
    lists: () => (
      <Column gap={8}>
        <ul><li>one</li><li>two <strong>bold</strong></li><li>three<ul><li>nested a</li><li>nested b</li></ul></li></ul>
        <ul style={{ padding: { left: 24 } }}>{["x", "y", "z"].map(item => <li key={item}>{item}</li>)}</ul>
      </Column>
    ),
  },
});
