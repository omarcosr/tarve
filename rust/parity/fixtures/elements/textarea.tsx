import { Column, signal, Text } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("textarea", {
  base: () => <textarea />,
  scenarios: {
    states: () => (
      <Column gap={4}>
        <textarea value={"line\r\nnext"} placeholder="type" submitOnEnter />
        <textarea value="a long line kept whole" wrap="off" />
        <textarea defaultValue="uncontrolled" />
        <textarea disabled value="disabled" />
      </Column>
    ),
    controlled: {
      render: () => {
        const text = signal("");
        return <Column><textarea id="ta" value={text.value} onChange={next => { text.value = next; }} /><Text>{text}</Text></Column>;
      },
      steps: [fire("ta", "onChange", "two\nlines")],
    },
  },
});
