import { Column, Direction, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Direction", {
  base: () => <Direction><Text>a</Text></Direction>,
  scenarios: {
    directions: () => <Column><Direction dir="rtl" orientation="vertical"><Text>rtl</Text><Text>second</Text></Direction><Direction dir="ltr" gap={8}><Text>ltr</Text></Direction></Column>,
  },
});
