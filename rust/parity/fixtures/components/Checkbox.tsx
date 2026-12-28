import { Checkbox, Column, signal } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("Checkbox", {
  base: () => <Checkbox checked={false} label="Check" />,
  scenarios: {
    states: () => <Column><Checkbox checked label="Check" onCheckedChange={() => {}} /><Checkbox checked={false} label="Off" disabled /><Checkbox checked label="Styled" style={{ foreground: "#123456" }} /></Column>,
    toggle: {
      render: () => {
        const on = signal(false);
        return <Checkbox id="cb" checked={on.value} label="Remember me" onCheckedChange={next => { on.value = next; }} />;
      },
      steps: [fire("cb", "onClick"), fire("cb", "onClick")],
    },
  },
});
