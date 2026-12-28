import { Button, Flyout, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Flyout", {
  base: () => <Flyout id="fly" open={false} anchor={<Button>Anchor</Button>}><Text>Flown</Text></Flyout>,
  scenarios: {
    open: () => <Flyout id="fly" open placement="right-end" offset={8} lightDismiss anchor={<Button>Anchor</Button>} anchorStyle={{ padding: 2 }} contentStyle={{ padding: 8 }} label="Menu"><Text>Flown</Text></Flyout>,
  },
});
