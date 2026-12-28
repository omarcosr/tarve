import { List, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("List", {
  base: () => <List items={["x", "y", "z"]} renderItem={item => <Text>{item}</Text>} />,
  sweep: { skip: { keyForItem: "one key for every item would repeat; the list scenario gives each its own" } },
  scenarios: {
    list: () => <List id="list" gap={3} items={["x", "y", "z"]} renderItem={item => <Text>{item}</Text>} keyForItem={item => item} orientation="vertical" />,
  },
});
