import { Menubar } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Menubar", {
  base: () => <Menubar menus={[{ value: "file", label: "File", items: [{ value: "open", label: "Open" }, { value: "save", label: "Save" }, { value: "close", label: "Close" }] }, { value: "edit", label: "Edit", items: [{ value: "undo", label: "Undo" }] }, { value: "view", label: "View", items: [{ value: "zoom", label: "Zoom" }] }]} />,
  scenarios: {
    open: () => <Menubar id="mb" openMenu="edit" menus={[{ value: "file", label: "File", items: [{ value: "open", label: "Open" }] }, { value: "edit", label: "Edit", items: [{ value: "undo", label: "Undo", shortcut: "Ctrl+Z", checked: true }] }]} />,
  },
});
