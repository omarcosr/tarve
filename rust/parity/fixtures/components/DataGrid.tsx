import { DataGrid, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("DataGrid", {
  base: () => <DataGrid columns={[{ key: "x", header: "X" }, { key: "y", header: "Y" }, { key: "z", header: "Z" }]} rows={[{ x: "a", y: "b", z: "c" }, { x: "d", y: "e", z: "f" }, { x: "g", y: "h", z: "i" }]} rowKey={(_, index) => index} />,
  scenarios: {
    // go/parity/fixtures.tsx desktop and dataGrid.
    grid: () => (
      <DataGrid id="grid" height={200} rowHeight={30} sort={{ column: "name", direction: "desc" }} selectionMode="multiple" selectedKeys={[2]} rowKey={row => row.id}
        columns={[{ key: "name", header: "Name", sortable: true }, { key: "size", header: "Size", align: "end", width: 80 }]}
        rows={[{ id: 1, name: "alpha", size: 3 }, { id: 2, name: "beta", size: 10 }, { id: 3, name: "Gamma", size: 2 }]} filter="a" filterMode="local" />
    ),
    wide: () => (
      <DataGrid id="wide" height={160} rowHeight={30} rowKey={row => row.id} rows={[{ id: 1, name: "alpha", size: 3 }, { id: 2, name: "beta", size: 10 }]} selectionMode="single" selectedKeys={[2]}
        sort={{ column: "name", direction: "asc" }} empty={<Text>none</Text>}
        columns={[
          { key: "size", header: "Size", width: 70, frozen: "end", align: "end" },
          { key: "name", header: "Name", width: 120, frozen: "start", sortable: true, resizable: true, minWidth: 60, maxWidth: 300 },
          { key: "id", header: "Id", reorderable: true },
        ]} />
    ),
    // go/parity/fixtures.tsx dataGrid: an editable grid, right to left.
    edit: () => (
      <DataGrid id="edit" height={160} rowHeight={30} rowKey={row => row.id} rows={[{ id: 1, name: "alpha", size: 3 }, { id: 2, name: "beta", size: 10 }]} selectionMode="multiple" selectedKeys={[1]}
        style={{ textDirection: "rtl" }}
        columns={[{ key: "name", header: "Name", editable: true, frozen: "start", width: 100 }, { key: "size", header: "Size", sortable: true }]} />
    ),
  },
});
