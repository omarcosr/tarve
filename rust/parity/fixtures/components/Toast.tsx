import { Column, Toast } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Toast", {
  base: () => <Toast id="t" title="Hello" />,
  scenarios: {
    toasts: () => <Column><Toast id="lone" title="Lone" variant="destructive" /><Toast id="act" title="Saved" description="Undo?" action={{ label: "Undo", onClick: () => {} }} onDismiss={() => {}} /></Column>,
  },
});
