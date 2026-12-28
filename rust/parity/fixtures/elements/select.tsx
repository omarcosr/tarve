import { Column, signal, Text } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("select", {
  base: () => <select><option value="a">A</option></select>,
  scenarios: {
    states: () => (
      <Column gap={4}>
        <select value="b"><option value="a">Apple</option><option value="b">Banana</option><option value="c" disabled>Cherry</option></select>
        <select placeholder="Pick one"><option value="a">Apple</option></select>
        <select open defaultValue="b"><option value="a">Apple</option><option value="b">Banana</option></select>
        <select disabled><option value="a">Apple</option></select>
      </Column>
    ),
    controlled: {
      render: () => {
        const fruit = signal("a");
        return <Column><select id="fruit" value={fruit.value} onValueChange={next => { fruit.value = next; }}><option value="a">Apple</option><option value="b">Banana</option></select><Text>{fruit}</Text></Column>;
      },
      steps: [fire("fruit-trigger", "onClick")],
    },
  },
});
