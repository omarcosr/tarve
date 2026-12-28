import { Row, signal, Toggle } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("Toggle", {
  base: () => <Toggle pressed={false}>B</Toggle>,
  scenarios: {
    states: () => <Row gap={4}><Toggle pressed label="Bold" variant="outline" size="sm">B</Toggle><Toggle pressed={false} label="Glass" glass={{ variant: "clear", appearance: "dark" }}>G</Toggle><Toggle pressed={false} disabled>D</Toggle></Row>,
    press: {
      render: () => {
        const bold = signal(false);
        return <Toggle id="tg" pressed={bold.value} onPressedChange={next => { bold.value = next; }} label="Bold">B</Toggle>;
      },
      steps: [fire("tg", "onClick"), fire("tg", "onClick")],
    },
  },
});
