import { Button, Empty, Icon } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Empty", {
  base: () => <Empty title="Nothing" />,
  scenarios: {
    empty: () => <Empty title="Nothing" description="Add one" action={<Button>Add</Button>} icon={<Icon name="folder" />} />,
  },
});
