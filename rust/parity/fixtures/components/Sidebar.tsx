import { Row, Sidebar, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Sidebar", {
  base: () => <Sidebar items={[{ value: "inbox", label: "Inbox" }, { value: "sent", label: "Sent" }, { value: "trash", label: "Trash" }]} />,
  scenarios: {
    sidebars: () => (
      <Row>
        <Sidebar id="side" value="inbox" width={220} header={<Text>Mail</Text>} footer={<Text>v1</Text>} items={[{ value: "inbox", label: "Inbox", icon: "check", badge: <Text>3</Text> }, { value: "sent", label: "sent" }]} />
        <Sidebar id="narrow" collapsed collapsedWidth={48} items={[{ value: "inbox", label: "Inbox" }]} />
      </Row>
    ),
  },
});
