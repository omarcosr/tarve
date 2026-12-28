import { Button, Popover, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Popover", {
  base: () => <Popover id="pop" open={false} trigger={<Button>Open</Button>}><Text>Body</Text></Popover>,
  scenarios: {
    open: () => <Popover id="pop" open trigger={<Button>Open</Button>} side="top" label="Details" contentStyle={{ padding: 12 }} triggerStyle={{ padding: 2 }}><Text>Body</Text></Popover>,
  },
});
