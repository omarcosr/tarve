import { signal, Tabs, Text } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("Tabs", {
  base: () => <Tabs value="one" items={[{ value: "one", label: "One", content: <Text>1</Text> }, { value: "two", label: "Two", content: <Text>2</Text> }, { value: "three", label: "Three", content: <Text>3</Text> }]} />,
  scenarios: {
    states: () => <Tabs value="two" items={[{ value: "one", label: "One", content: <Text>1</Text> }, { value: "two", label: "Two", content: <Text>2</Text> }, { value: "three", label: "Three", content: <Text>3</Text>, disabled: true }]} />,
    switch: {
      render: () => {
        const tab = signal("one");
        return <Tabs id="tabs" value={tab.value} onValueChange={next => { tab.value = next; }} items={[{ value: "one", label: "One", content: <Text>first</Text> }, { value: "two", label: "Two", content: <Text>second</Text> }]} />;
      },
      steps: [fire("tabs/0/k:two", "onClick"), fire("tabs/0/k:one", "onClick")],
    },
  },
});
