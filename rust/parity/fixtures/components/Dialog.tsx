import { Button, Dialog, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Dialog", {
  base: () => <Dialog open={false}><Text>body</Text></Dialog>,
  scenarios: {
    open: () => <Dialog open title="Rename" description="New name" footer={<Button>Save</Button>} width={420} showClose closeOnEscape closeOnOverlay={false} scrollBody><Text>Dialog body</Text></Dialog>,
    closed: () => <Dialog open={false} title="Hidden"><Text>not shown</Text></Dialog>,
  },
});
