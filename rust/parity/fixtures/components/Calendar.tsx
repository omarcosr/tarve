import { Calendar, Column } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Calendar", {
  base: () => <Calendar month="2024-02" />,
  sweep: { samples: { month: "2024-03", min: "2024-02-03", max: "2024-02-27", value: "2024-02-10", rangeStart: "2024-02-05", rangeEnd: "2024-02-09" } },
  scenarios: {
    months: () => (
      <Column>
        <Calendar id="cal" month="2024-02" value="2024-02-29" min="2024-02-03" weekStartsOn={1} isDateDisabled={date => date.endsWith("10")} />
        <Calendar id="span" month="2024-04" rangeStart="2024-03-28" rangeEnd="2024-04-03" min="2024-04-02" autoFocus />
      </Column>
    ),
  },
});
