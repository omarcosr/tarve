import { Badge, Row } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Badge", {
  base: () => <Badge>new</Badge>,
  scenarios: {
    badges: () => <Row gap={4}><Badge variant="outline">new</Badge><Badge variant="destructive">!</Badge><Badge>default</Badge></Row>,
  },
});
