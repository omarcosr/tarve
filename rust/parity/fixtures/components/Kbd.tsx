import { Kbd, Row, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Kbd", {
  base: () => <Kbd>Ctrl</Kbd>,
  scenarios: {
    keys: () => <Row gap={4}><Kbd>Ctrl</Kbd><Text>+</Text><Kbd style={{ fontSize: 16 }}>S</Kbd></Row>,
  },
});
