import { Collapsible, Column, signal, Text } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("Collapsible", {
  base: () => <Collapsible open={false} trigger={<Text>More</Text>}><Text>Hidden</Text></Collapsible>,
  scenarios: {
    states: () => <Column><Collapsible id="more" open trigger={<Text>More</Text>} label="More"><Text>Hidden</Text></Collapsible><Collapsible open={false} disabled trigger={<Text>Off</Text>}><Text>x</Text></Collapsible></Column>,
    open: {
      render: () => {
        const open = signal(false);
        return <Collapsible id="col" open={open.value} onOpenChange={next => { open.value = next; }} trigger={<Text>Details</Text>}><Text>Shown when open</Text></Collapsible>;
      },
      steps: [fire("col-trigger", "onClick"), fire("col-trigger", "onClick")],
    },
  },
});
