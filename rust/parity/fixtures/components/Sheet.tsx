import { Button, Column, Sheet, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Sheet", {
  base: () => <Sheet open={false}><Text>body</Text></Sheet>,
  scenarios: {
    sides: () => <Column><Sheet open side="left" title="Panel" description="Side" size={280} footer={<Button>Close</Button>}><Text>Sheet body</Text></Sheet></Column>,
  },
});
