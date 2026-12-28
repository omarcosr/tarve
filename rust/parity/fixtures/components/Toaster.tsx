import { Toaster } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Toaster", {
  base: () => <Toaster toasts={[{ id: "t1", title: "Hello" }, { id: "t2", title: "Saved" }, { id: "t3", title: "Sent" }]} />,
  sweep: { split: true },
  scenarios: {
    stack: () => <Toaster id="toasts" position="top-left" onDismiss={() => {}} toasts={[{ id: "t1", title: "Hello", description: "World", variant: "success", action: { label: "Undo", onClick: () => {} } }, { id: "t2", title: "Plain" }]} />,
  },
});
