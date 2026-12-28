import { Column, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("abbr", {
  base: () => <abbr>sweep</abbr>,
  scenarios: {
    inline: () => (
      <Column gap={4}>
        <Text>The <abbr title="World Health Organization">WHO</abbr> said <abbr title="as soon as possible" style={{ textDecoration: "underline" }}>ASAP</abbr>.</Text>
        <abbr title="loose">loose</abbr>
      </Column>
    ),
  },
});
