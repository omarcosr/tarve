import { Bubble, Column, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Bubble", {
  base: () => <Bubble>Hi</Bubble>,
  scenarios: {
    bubbles: () => <Column><Bubble side="outgoing">Hi <Text color="#ff0000">red</Text></Bubble><Bubble side="incoming" variant="secondary" maxWidth="60%">Long message</Bubble></Column>,
  },
});
