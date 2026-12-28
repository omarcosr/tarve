import { Button, Column, Row, Text, signal } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("Button", {
  base: () => <Button>Go</Button>,
  scenarios: {
    variants: () => (
      <Row gap={8}>
        <Button id="default">Default</Button>
        <Button variant="destructive" size="sm">Delete <Text>now</Text></Button>
        <Button variant="ghost" style={{ fontWeight: 700, hover: { background: "#eeeeee" } }}>Ghost</Button>
        <Button variant="outline" size="lg" disabled>Off</Button>
        <Button glass={{ appearance: "dark" }} variant="secondary">Glass</Button>
      </Row>
    ),
    counter: {
      render: () => {
        const count = signal(0);
        return (
          <Column gap={4}>
            <Text id="count">{count}</Text>
            <Button id="inc" onClick={() => { count.value += 1; }}>Increment</Button>
            <Button id="dec" onClick={() => count.value--}>Decrement</Button>
          </Column>
        );
      },
      steps: [fire("inc", "onClick"), fire("inc", "onClick"), fire("dec", "onClick")],
    },
  },
});
