import { AppMenuBar } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("AppMenuBar", {
  base: () => <AppMenuBar items={[{ label: "File", items: [{ label: "New" }, { label: "Open" }, { label: "Save" }] }, { label: "Edit", items: [{ label: "Undo" }] }, { label: "View", items: [{ label: "Zoom" }] }]} />,
  sweep: { split: true },
  scenarios: {
    // go/parity/fixtures.tsx menus.
    menus: () => <AppMenuBar id="bar" onSelect={() => {}} items={[{ label: "&File", items: [{ id: "new", label: "&New", accelerator: "Ctrl+N" }, { type: "separator" }, { label: "Recent", items: [{ label: "a.txt" }] }] }, { label: "&Help", disabled: true }, { label: "About" }]} />,
  },
});
