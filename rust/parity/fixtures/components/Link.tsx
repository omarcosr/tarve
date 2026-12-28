import { Column, Icon, Link, Row, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Link", {
  base: () => <Link href="https://example.com">Docs</Link>,
  scenarios: {
    links: () => (
      <Column gap={4}>
        <Link href="https://example.com" style={{ fontSize: 18 }}>Docs</Link>
        <Link href="https://example.com/off" disabled label="Off link">Off</Link>
        <Link href="https://example.com/x" onClick={() => {}}><Row gap={4}><Icon name="info" /><Text>with icon</Text></Row></Link>
      </Column>
    ),
  },
});
