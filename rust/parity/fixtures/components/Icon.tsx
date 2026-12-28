import { Icon, Row } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Icon", {
  base: () => <Icon name="check" />,
  sweep: { samples: { children: { markup: '<path d="M4 12h16" />' } } },
  scenarios: {
    icons: () => <Row gap={4}><Icon name="check" size={24} color="#16a34a" strokeWidth={3} /><Icon name="chevron-right" /><Icon iconNode={[["path", { d: "M5 12h14" }]]} size={16} /></Row>,
  },
});
