import { Table, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Table", {
  base: () => <Table columns={[{ key: "name", header: "Name", accessor: "name" }, { key: "city", header: "City", accessor: "city" }, { key: "team", header: "Team", accessor: "team" }]} data={[{ name: "Ann", city: "Oslo", team: "A" }, { name: "Bo", city: "Rome", team: "B" }, { name: "Cy", city: "Lima", team: "C" }]} />,
  // A key per row: the sweep's handler sample (`() => 0`) gives every row the same one.
  sweep: { samples: { rowKey: { markup: "row => row.name", rust: "move |row, _| row.name.clone()" } } },
  scenarios: {
    people: () => <Table id="people" columns={[{ key: "name", header: "Name", accessor: "name" }, { key: "age", header: "Age", accessor: "age", width: 60, align: "end" }]} data={[{ name: "Ann", age: 31 }, { name: "Bo", age: 0 }]} rowKey={row => row.name} onRowClick={() => {}} />,
    empty: () => <Table columns={[{ key: "x", header: "X" }]} data={[]} empty={<Text>No rows</Text>} />,
  },
});
