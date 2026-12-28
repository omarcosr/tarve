import { Column, signal, Text } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("details", {
  base: () => <details><summary>more</summary>body</details>,
  scenarios: {
    states: () => (
      <Column gap={4}>
        <details open><summary>Open</summary><Text>shown</Text></details>
        <details><summary>Closed</summary><Text>hidden</Text></details>
      </Column>
    ),
    // Uncontrolled: a click on its summary toggles it.
    toggle: {
      render: () => <details id="more"><summary>More</summary><Text>Hidden until opened</Text></details>,
      steps: [fire("more-summary", "onClick"), fire("more-summary", "onClick")],
    },
    // Controlled: onToggle tells, open follows the signal.
    controlled: {
      render: () => {
        const open = signal(false);
        return <details id="ctl" open={open.value} onToggle={next => { open.value = next; }}><summary>Controlled</summary><Text>Body</Text></details>;
      },
      steps: [fire("ctl-summary", "onClick")],
    },
  },
});
