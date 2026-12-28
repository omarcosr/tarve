import { Column } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("ol", {
  base: () => <ol><li>item</li></ol>,
  scenarios: {
    lists: () => (
      <Column gap={8}>
        <ol><li>one</li><li>two</li></ol>
        <ol start={7}><li>seventh</li><li>eighth<ol><li>inner</li></ol></li></ol>
      </Column>
    ),
  },
});
