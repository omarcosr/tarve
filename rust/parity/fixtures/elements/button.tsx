import { Column, Row, signal, Text } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("button", {
  base: () => <button>Go</button>,
  scenarios: {
    kinds: () => (
      <Row gap={8}>
        <button>Plain</button>
        <button type="submit" variant="destructive" size="sm">Submit</button>
        <button disabled style={{ padding: 10, hover: { background: "#eeeeee" } }}>Off</button>
        <button control={{ role: "switch", checked: true, label: "Wi-Fi" }}>Wi-Fi</button>
      </Row>
    ),
    click: {
      render: () => {
        const clicks = signal(0);
        return <Column><button id="b" onClick={() => { clicks.value += 1; }}>Click</button><Text>{clicks}</Text></Column>;
      },
      steps: [fire("b", "onClick"), fire("b", "onClick")],
    },
  },
});
