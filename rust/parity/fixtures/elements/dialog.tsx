import { Column, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("dialog", {
  base: () => <dialog open>box</dialog>,
  scenarios: {
    // Shown only while open, as in HTML.
    states: () => (
      <Column gap={8}>
        <dialog open style={{ padding: 16, radius: 8 }} aria-label="Shown"><Text>open dialog</Text></dialog>
        <dialog><Text>closed dialog</Text></dialog>
        <dialog open={false}><Text>closed too</Text></dialog>
      </Column>
    ),
  },
});
