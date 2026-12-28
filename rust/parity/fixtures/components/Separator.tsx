import { Column, Row, Separator, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Separator", {
  base: () => <Separator />,
  scenarios: {
    separators: () => <Column><Separator /><Row style={{ height: 30 }}><Text>a</Text><Separator orientation="vertical" /><Text>b</Text></Row></Column>,
  },
});
