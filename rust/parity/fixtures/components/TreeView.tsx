import { Column, TreeView } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("TreeView", {
  base: () => <TreeView nodes={[{ id: "a", label: "A" }, { id: "b", label: "B" }, { id: "c", label: "C" }]} />,
  sweep: { samples: { selectedId: "a" } },
  scenarios: {
    trees: () => (
      <Column>
        <TreeView id="tree" expandedIds={["root"]} selectedId="leaf" indent={20} rowHeight={28} nodes={[{ id: "root", label: "Root", icon: "check", children: [{ id: "leaf", label: "Leaf" }, { id: "off", label: "Off", disabled: true }] }, { id: "closed", label: "Closed", children: [{ id: "inner", label: "Inner" }] }]} />
        <TreeView id="multi" selectionMode="multiple" selectedIds={["a"]} nodes={[{ id: "a", label: "A" }]} style={{ textDirection: "rtl" }} />
      </Column>
    ),
  },
});
