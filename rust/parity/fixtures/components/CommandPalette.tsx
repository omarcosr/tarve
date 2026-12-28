import { CommandPalette } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("CommandPalette", {
  base: () => <CommandPalette id="palette" open={false} query="" items={[{ value: "new", label: "New" }, { value: "open", label: "Open" }, { value: "save", label: "Save" }]} />,
  scenarios: {
    open: () => <CommandPalette id="palette" open query="n" width={480} items={[{ value: "new", label: "New" }, { value: "near", label: "Near", group: "Go" }]} />,
  },
});
