import { ScrollArea, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("ScrollArea", {
  base: () => <ScrollArea><Text>a</Text><Text>b</Text><Text>c</Text></ScrollArea>,
  scenarios: {
    area: () => <ScrollArea id="area" style={{ height: 50 }} orientation="both"><Text>Scrolled</Text><Text>more</Text><Text>and more</Text></ScrollArea>,
  },
});
