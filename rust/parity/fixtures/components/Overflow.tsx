import { Overflow, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Overflow", {
  base: () => <Overflow id="o" items={["a", "b", "c"]} renderItem={item => <Text>{item}</Text>} />,
  sweep: { skip: { itemKey: "one key for every item would repeat; the tools scenario gives each its own" } },
  scenarios: {
    tools: () => <Overflow id="tools" items={["a", "b", "c"]} gap={4} max={300} renderItem={item => <Text>{item}</Text>} renderOverflow={hidden => <Text>{hidden.length}</Text>} itemKey={item => item} direction="row" />,
  },
});
