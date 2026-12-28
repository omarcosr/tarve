import { Column, Item, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Item", {
  base: () => <Item title="Row" />,
  scenarios: {
    items: () => <Column><Item title="Row" description="Detail" selected onClick={() => {}} /><Item title="Static" leading={<Text>L</Text>} trailing={<Text>T</Text>} disabled /></Column>,
  },
});
