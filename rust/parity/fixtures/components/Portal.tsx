import { Column, Portal, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Portal", {
  base: () => <Portal><Text>over</Text></Portal>,
  scenarios: {
    layers: () => <Column><Text>under</Text><Portal id="layer" style={{ padding: 8 }}><Text>Over</Text></Portal></Column>,
  },
});
