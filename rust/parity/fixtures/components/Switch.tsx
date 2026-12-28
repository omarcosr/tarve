import { Column, signal, Switch } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("Switch", {
  base: () => <Switch checked={false} label="On" />,
  scenarios: {
    states: () => <Column><Switch checked label="On" /><Switch checked={false} label="Off" style={{ foreground: "#123456" }} /><Switch id="gs" checked glass label="Wi-Fi" /><Switch glass="clear" label="Off" checked={false} style={{ textDirection: "rtl" }} disabled /></Column>,
    toggle: {
      render: () => {
        const on = signal(true);
        return <Switch id="sw" checked={on.value} label="Wi-Fi" onCheckedChange={next => { on.value = next; }} />;
      },
      steps: [fire("sw", "onClick")],
    },
  },
});
