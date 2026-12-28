import { Button, Column, Row, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Row", {
  base: () => <Row><Text>a</Text><Text>b</Text><Text>c</Text></Row>,
  scenarios: {
    layout: () => (
      <Row id="box" gap={8} padding={{ top: 4, left: 12 }} flex={1} align="center" justify="between" style={{ background: "#f4f4f5", radius: 6, borderWidth: 1, borderColor: "#d4d4d8", hover: { background: "#e4e4e7" }, focusVisible: { outlineWidth: 2 } }}>
        <Text>first</Text>
        <Row style={{ width: 20, height: 20, background: "#ff0000", first: { radius: 4 }, last: { opacity: 0.5 } }} />
        <Text style={{ flex: 1 }}>grows</Text>
      </Row>
    ),
    // go/parity/fixtures.tsx interactivity: disabled subtrees, inert, focus within.
    interactivity: () => (
      <Row id="form" disabled disableAutoDimming onFocusEnter={() => {}} onFocusLeave={() => {}}>
        <Button id="save">Save</Button>
        <Row id="aside" inert><Text>hidden</Text></Row>
      </Row>
    ),
    // go/parity/fixtures.tsx keys: keys that look like paths, numbers and symbols.
    keys: () => (
      <Column>
        <Column>{["fruits", "fruits/c", "fruits/0", "a#1", "50%", "7"].map(key => <Row key={key}><Text>{key}</Text></Row>)}</Column>
        <Column><Text>single</Text></Column>
      </Column>
    ),
  },
});
