import { DataGrid, Window } from "@tarve/core";
import { compileTree } from "../../packages/core/src/reconciler";

const rows = ["Item 10", "área 2", "item 2", "AREA 02", "Item 01", "Órbita 🟠", "中 12", "中 4"]
  .map((label, id) => ({ id, label }));
const options = { numeric: true, sensitivity: "base" } as const;
const column = { key: "label", header: "Label", sortable: true };

for (const direction of ["asc", "desc"] as const) {
  for (const filter of ["", "item", "中"]) {
    const tree = compileTree(<Window><DataGrid id="grid" rows={rows} rowKey={row => row.id}
      columns={[column]} sort={{ column: "label", direction }} filter={filter}
      height={640} rowHeight={36} /></Window>);
    const actual = [...tree.nodes.keys()].filter(id => /^grid-row-\d+$/.test(id));
    const expected = rows.filter(row => row.label.toLocaleLowerCase().includes(filter))
      .sort((a, b) => (direction === "asc" ? 1 : -1) * a.label.localeCompare(b.label, undefined, options))
      .map(row => `grid-row-${row.id}`);
    if (actual.join(",") !== expected.join(",")) {
      throw new Error(JSON.stringify({ direction, filter, actual, expected }));
    }
  }
}
console.log(JSON.stringify({ cases: 6, result: "same localeCompare order" }));
