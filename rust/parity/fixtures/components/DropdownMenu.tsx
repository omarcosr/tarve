import { Button, DropdownMenu } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("DropdownMenu", {
  base: () => <DropdownMenu id="dd" open={false} trigger={<Button>Menu</Button>} items={[{ value: "a", label: "A" }, { value: "b", label: "B" }, { value: "c", label: "C" }]} />,
  scenarios: {
    open: () => <DropdownMenu id="dd" open side="bottom" trigger={<Button>Menu</Button>} label="Actions" items={[{ value: "copy", label: "Copy", shortcut: "Ctrl+C" }, { value: "cut", label: "Cut", disabled: true }]} onSelect={() => {}} />,
  },
});
