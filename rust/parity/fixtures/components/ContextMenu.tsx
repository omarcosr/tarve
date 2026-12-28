import { ContextMenu, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("ContextMenu", {
  base: () => <ContextMenu id="ctx" open={false} trigger={<Text>Area</Text>} items={[{ value: "a", label: "A" }, { value: "b", label: "B" }, { value: "c", label: "C" }]} />,
  scenarios: {
    open: () => <ContextMenu id="ctx" open trigger={<Text>Area</Text>} items={[{ value: "copy", label: "Copy", shortcut: "Ctrl+C" }, { value: "cut", label: "Cut", disabled: true }]} />,
  },
});
