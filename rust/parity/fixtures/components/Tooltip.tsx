import { Button, Text, Tooltip } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Tooltip", {
  base: () => <Tooltip id="tip" trigger={<Button>Hover</Button>} content={<Text>Tip</Text>} />,
  scenarios: {
    open: () => <Tooltip id="tip" open side="bottom" label="Tip label" trigger={<Button>Hover</Button>} content={<Text>Shown</Text>} contentStyle={{ padding: 6 }} />,
  },
});
