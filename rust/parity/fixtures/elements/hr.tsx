import { Column, Row, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("hr", {
  base: () => <hr />,
  scenarios: {
    rules: () => <Column gap={4}><hr /><Row style={{ height: 40 }}><Text>a</Text><hr orientation="vertical" /><Text>b</Text></Row><hr style={{ background: "#ff0000", height: 3 }} /></Column>,
  },
});
