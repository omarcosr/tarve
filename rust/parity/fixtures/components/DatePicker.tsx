import { DatePicker } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("DatePicker", {
  base: () => <DatePicker open={false} month="2024-03" />,
  sweep: { samples: { month: "2024-04", min: "2024-03-02", max: "2024-03-28", value: "2024-03-05" } },
  scenarios: {
    open: () => <DatePicker id="picker" open month="2024-03" value="2024-03-05" placeholder="Pick a date" min="2024-03-02" max="2024-03-28" weekStartsOn={1} formatValue={date => date} />,
  },
});
