import { Column, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("br", {
  base: () => <p>a<br />b</p>,
  scenarios: {
    lines: () => (
      <Column>
        <Text>first<br />second<br /><br />after an empty line</Text>
        <p>styled<br style={{ fontSize: 30 }} />break</p>
      </Column>
    ),
  },
});
