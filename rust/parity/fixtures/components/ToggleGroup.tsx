import { Column, signal, ToggleGroup } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("ToggleGroup", {
  base: () => <ToggleGroup value="a" items={[{ value: "a", label: "A" }, { value: "b", label: "B" }, { value: "c", label: "C" }]} />,
  sweep: { samples: { value: "a" }, skip: { type: "\"multiple\" needs an array value, which the base's string is not; the states scenario renders it" } },
  scenarios: {
    states: () => (
      <Column>
        <ToggleGroup id="align" value="left" items={[{ value: "left", label: "Left" }, { value: "right", label: "Right", disabled: true }]} />
        <ToggleGroup id="styles" type="multiple" value={["b"]} items={[{ value: "b", label: "Bold" }, { value: "i", label: "Italic" }]} />
        <ToggleGroup id="tabs" value="two" glass items={[{ value: "one", label: "One" }, { value: "two", label: "Two" }]} disabled />
      </Column>
    ),
    pick: {
      render: () => {
        const align = signal("a");
        return <ToggleGroup id="tgg" value={align.value} onValueChange={next => { align.value = String(next); }} items={[{ value: "a", label: "A" }, { value: "b", label: "B" }]} />;
      },
      steps: [fire("tgg-item-b", "onClick")],
    },
  },
});
