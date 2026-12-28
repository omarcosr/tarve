import { AlertDialog } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("AlertDialog", {
  base: () => <AlertDialog open={false} title="Delete?" />,
  scenarios: {
    open: () => <AlertDialog open title="Delete?" description="It goes for good" actionLabel="Delete" actionVariant="destructive" cancelLabel="Keep" onAction={() => {}} onCancel={() => {}} />,
    disabled: () => <AlertDialog open title="Wait" actionDisabled closeOnEscape={false} />,
  },
});
