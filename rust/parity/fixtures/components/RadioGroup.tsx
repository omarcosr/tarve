import { Column, RadioGroup, signal, Text, View } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("RadioGroup", {
  base: () => <RadioGroup value="a" options={[{ value: "a", label: "A" }, { value: "b", label: "B" }, { value: "c", label: "C" }]} />,
  scenarios: {
    states: () => (
      <Column>
        <RadioGroup value="b" orientation="horizontal" options={[{ value: "a", label: "A" }, { value: "b", label: "B" }, { value: "c", label: "C", disabled: true }]} />
        <RadioGroup value="a" disabled options={[{ value: "a", label: "A" }]} />
        <View style={{ textDirection: "rtl" }}><RadioGroup value="a" orientation="horizontal" options={[{ value: "a", label: "A" }, { value: "b", label: "B" }]} /></View>
      </Column>
    ),
    choose: {
      render: () => {
        const choice = signal("a");
        return <Column><RadioGroup id="rg" value={choice.value} onValueChange={next => { choice.value = next; }} options={[{ value: "a", label: "A" }, { value: "b", label: "B" }]} /><Text>{choice}</Text></Column>;
      },
      steps: [fire("rg/k:b", "onClick")],
    },
  },
});
