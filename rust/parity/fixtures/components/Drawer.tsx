import { Drawer, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Drawer", {
  base: () => <Drawer open={false}><Text>body</Text></Drawer>,
  scenarios: {
    open: () => <Drawer open title="Drawer" description="From below" side="bottom" size={200} showClose><Text>Drawer body</Text></Drawer>,
  },
});
