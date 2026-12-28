import { Column, signal, Text, TextArea } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("TextArea", {
  base: () => <TextArea />,
  scenarios: {
    states: () => (
      <Column>
        <TextArea value={"line\r\nnext"} placeholder="type" submitOnEnter />
        <TextArea value="a long line kept whole" wrap="off" />
        <TextArea id="note" enterKeyHint="send" autoCapitalize="sentences" autoCorrect spellCheck="true" onSelectionChange={() => {}} followTail />
      </Column>
    ),
    typing: {
      render: () => {
        const text = signal("");
        return <Column><TextArea id="ta" value={text.value} onChange={next => { text.value = next; }} /><Text>{text}</Text></Column>;
      },
      steps: [fire("ta", "onChange", "first\nsecond")],
    },
  },
});
