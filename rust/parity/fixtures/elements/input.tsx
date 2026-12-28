import { Column, signal, Text } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("input", {
  base: () => <input />,
  scenarios: {
    types: () => (
      <Column gap={4}>
        <input placeholder="text" />
        <input type="password" value="secret" />
        <input type="number" min={0} max={10} step={2} value="4" />
        <input type="checkbox" label="Checked" checked />
        <input type="checkbox" label="Unchecked" defaultChecked={false} />
        <input type="radio" name="r" label="Radio" checked />
        <input type="range" min={0} max={100} value="30" />
        <input type="file" accept=".png" multiple />
        <input type="color" value="#ff0000" />
        <input type="date" value="2024-02-29" />
        <input readOnly value="read only" maxLength={20} />
        <input disabled value="disabled" />
      </Column>
    ),
    controlled: {
      render: () => {
        const name = signal("");
        return (
          <Column>
            <input id="name" value={name.value} onChange={next => { name.value = next; }} />
            <Text id="echo">{name}</Text>
          </Column>
        );
      },
      steps: [fire("name", "onChange", "Ann"), fire("name", "onChange", "Ann Lee")],
    },
    checkbox: {
      render: () => {
        const on = signal(false);
        return <input id="cb" type="checkbox" label="Toggle" checked={on.value} onCheckedChange={next => { on.value = next; }} />;
      },
      steps: [fire("cb", "onClick"), fire("cb", "onClick")],
    },
  },
});
