import { Button, Column, Message, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Message", {
  base: () => <Message>Hello</Message>,
  scenarios: {
    messages: () => (
      <Column>
        <Message id="m1" side="outgoing" author="ann lee" timestamp="9:00" actions={<Button>Reply</Button>}>Hello</Message>
        <Message avatarSrc="https://example.com/a.png" avatarFallback="BO" bubbleVariant="secondary"><Column><Text>Nested</Text></Column></Message>
      </Column>
    ),
  },
});
