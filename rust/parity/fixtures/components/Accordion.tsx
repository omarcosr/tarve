import { Accordion, signal, Text } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("Accordion", {
  base: () => <Accordion items={[{ value: "x", title: "X", content: <Text>open</Text> }, { value: "y", title: "Y", content: <Text>open y</Text> }, { value: "z", title: "Z", content: <Text>open z</Text> }]} />,
  scenarios: {
    states: () => <Accordion value="x" items={[{ value: "x", title: "X", content: <Text>open</Text> }, { value: "y", title: "Y", content: <Text>closed</Text>, disabled: true }]} />,
    expand: {
      render: () => {
        const open = signal<string | undefined>("x");
        return <Accordion id="acc" value={open.value} onValueChange={next => { open.value = next; }} items={[{ value: "x", title: "X", content: <Text>first</Text> }, { value: "y", title: "Y", content: <Text>second</Text> }]} />;
      },
      steps: [fire("acc/k:y/0", "onClick"), fire("acc/k:y/0", "onClick")],
    },
  },
});
