import { DataTable, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("DataTable", {
  base: () => <DataTable columns={[{ key: "x", header: "X", accessor: "x" }, { key: "y", header: "Y", accessor: "y" }, { key: "z", header: "Z", accessor: "z" }]} data={[{ x: "a", y: "b", z: "c" }, { x: "d", y: "e", z: "f" }, { x: "g", y: "h", z: "i" }]} />,
  // A key per row: the sweep's handler sample (`() => 0`) gives every row the same one.
  sweep: { samples: { rowKey: { markup: "row => row.x", rust: "move |row, _| row.x.clone()" } } },
  scenarios: {
    rows: () => <DataTable columns={[{ key: "name", header: "Name", accessor: "name" }]} data={[{ name: "Ann" }, { name: "Bo" }]} rowKey={row => row.name} onRowClick={() => {}} empty={<Text>none</Text>} />,
  },
});
