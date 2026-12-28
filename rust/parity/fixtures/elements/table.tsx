import { fixture } from "../../lib/fixture";

export default fixture("table", {
  base: () => <table><tbody><tr><td>cell</td></tr></tbody></table>,
  scenarios: {
    full: () => (
      <table style={{ borderWidth: 1 }}>
        <caption>People</caption>
        <thead><tr><th>Name</th><th colSpan={2}>Age and note</th></tr></thead>
        <tbody>
          <tr><td>Ann</td><td rowSpan={2}>31</td><td>x</td></tr>
          <tr><td>Bo</td><td>y</td></tr>
        </tbody>
        <tfoot><tr><td colSpan={3}>2 people</td></tr></tfoot>
      </table>
    ),
    // Text directly in a table renders before it, as the HTML parser moves it.
    misplaced: () => <table>loose text<tr><td>a</td><td>b</td></tr></table>,
  },
});
