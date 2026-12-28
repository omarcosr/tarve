import { HoverCard, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("HoverCard", {
  base: () => <HoverCard open={false} trigger={<Text>Name</Text>}><Text>Card</Text></HoverCard>,
  scenarios: {
    open: () => <HoverCard id="hover" open side="right" width={240} trigger={<Text>Name</Text>}><Text>Card</Text></HoverCard>,
  },
});
