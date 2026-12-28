import { Column, Select, signal, Text } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("Select", {
  base: () => <Select id="s" options={[{ value: "a", label: "Apple" }, { value: "b", label: "Banana" }, { value: "c", label: "Cherry" }]} />,
  scenarios: {
    states: () => (
      <Column>
        <Select id="fruit" value="b" open options={[{ value: "a", label: "Apple" }, { value: "b", label: "Banana", disabled: true }]} aria-describedby="hint" />
        <Select id="glassy" open glass="clear" options={[{ value: "a", label: "Apple" }]} />
        <Select id="empty" placeholder="Pick" options={[{ value: "a", label: "Apple" }]} disabled />
      </Column>
    ),
    open: {
      render: () => {
        const fruit = signal("a");
        return <Column><Select id="sel" value={fruit.value} onValueChange={next => { fruit.value = next; }} options={[{ value: "a", label: "Apple" }, { value: "b", label: "Banana" }]} /><Text>{fruit}</Text></Column>;
      },
      steps: [fire("sel-trigger", "onClick")],
    },
  },
});
