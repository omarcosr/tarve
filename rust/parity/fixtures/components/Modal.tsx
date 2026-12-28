import { Button, Modal, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Modal", {
  base: () => <Modal open={false}><Text>body</Text></Modal>,
  scenarios: {
    open: () => <Modal open title="Modal" description="Over everything" footer={<Button>OK</Button>} onOpenChange={() => {}}><Text>Modal body</Text></Modal>,
  },
});
