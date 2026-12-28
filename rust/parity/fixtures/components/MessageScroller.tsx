import { MessageScroller, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("MessageScroller", {
  base: () => <MessageScroller><Text>Line 1</Text><Text>Line 2</Text><Text>Line 3</Text></MessageScroller>,
  scenarios: {
    scroller: () => <MessageScroller height={200} gap={4} onScroll={() => {}}><Text>Line</Text><Text>Another</Text></MessageScroller>,
  },
});
