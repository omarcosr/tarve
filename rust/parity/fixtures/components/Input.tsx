import { Column, Input, signal, Text, View } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("Input", {
  base: () => <Input />,
  scenarios: {
    // go/parity/fixtures.tsx editing.
    editing: () => (
      <Column>
        <Input id="code" type="tel" inputMode="numeric" enterKeyHint="done" autoCapitalize="off" autoCorrect="off" spellCheck={false} onSelectionChange={() => {}} />
        <Input id="plain" placeholder="plain" />
        <Input id="gi" glass={{ tint: "#ff000080" }} placeholder="Search" />
        <Input value="read only" readOnly maxLength={20} />
        <Input value="disabled" disabled />
      </Column>
    ),
    // scripts/runtime-parity-scenarios.ts input-align: textAlign, a right-to-left start, a centred placeholder.
    align: () => (
      <View style={{ position: "relative", flex: 1 }}>
        <Input id="left" value="MMMM" style={{ position: "absolute", left: 20, top: 10, width: 240, height: 36, padding: { left: 8, right: 8 }, borderWidth: 0, radius: 0, background: "#ffffff", foreground: "#000000", placeholderColor: "#0000ff", caretColor: "#ffffff", outlineWidth: 0, fontSize: 18, textAlign: "left" }} />
        <Input id="center" value="MMMM" style={{ position: "absolute", left: 20, top: 52, width: 240, height: 36, fontSize: 18, textAlign: "center" }} />
        <Input id="right" value="MMMM" style={{ position: "absolute", left: 20, top: 94, width: 240, height: 36, fontSize: 18, textAlign: "right" }} />
        <Input id="rtl" value="שלום עולם" style={{ position: "absolute", left: 20, top: 136, width: 240, height: 36, fontSize: 18, textAlign: "start" }} />
        <Input id="placeholder" value="" placeholder="Search" style={{ position: "absolute", left: 20, top: 178, width: 240, height: 36, fontSize: 18, textAlign: "center" }} />
      </View>
    ),
    typing: {
      render: () => {
        const name = signal("");
        return <Column><Input id="in" value={name.value} onChange={next => { name.value = next; }} placeholder="Name" /><Text>{name}</Text></Column>;
      },
      steps: [fire("in", "onChange", "Ann"), fire("in", "onChange", "")],
    },
  },
});
