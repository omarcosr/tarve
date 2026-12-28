import { Button, Column, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Column", {
  base: () => <Column><Text>a</Text><Text>b</Text><Text>c</Text></Column>,
  scenarios: {
    layout: () => (
      <Column id="box" gap={8} padding={{ top: 4, left: 12 }} flex={1} align="center" justify="between" style={{ background: "#f4f4f5", radius: 6, borderWidth: 1, borderColor: "#d4d4d8", hover: { background: "#e4e4e7" }, focusVisible: { outlineWidth: 2 } }}>
        <Text>first</Text>
        <Column style={{ width: 20, height: 20, background: "#ff0000", first: { radius: 4 }, last: { opacity: 0.5 } }} />
        <Text style={{ flex: 1 }}>grows</Text>
      </Column>
    ),
    // go/parity/fixtures.tsx interactivity: disabled subtrees, inert, focus within.
    interactivity: () => (
      <Column id="form" disabled disableAutoDimming onFocusEnter={() => {}} onFocusLeave={() => {}}>
        <Button id="save">Save</Button>
        <Column id="aside" inert><Text>hidden</Text></Column>
      </Column>
    ),
    // go/parity/fixtures.tsx biglist: 700 rows, loose text among them, variants by position, inline runs.
    biglist: () => (
      <Column>
        {Array.from({ length: 700 }, (_, i) => i % 7 === 3 ? `loose ${i}` : (
          <div key={i} style={{ height: 30, first: { background: "#ff0000" }, last: { background: "#00ff00" }, even: { padding: { left: i % 50 } } }}>
            <Text style={{ fontSize: 10 + (i % 5), color: i % 3 !== 0 ? "#111111" : "#222222" }}>Row {i} <strong onClick={() => {}}>go</strong></Text>
            <Text>{i % 11 === 0 ? <em>em {i}</em> : "plain"}</Text>
          </div>
        ))}
      </Column>
    ),
    // go/parity/fixtures.tsx textclient: an editor the app draws.
    textclient: () => (
      <Column>
        <Column id="editor" textClient={{ caret: { x: 12, y: 20, width: 1, height: 18 }, tab: true, multiline: true, value: "one\ntwo", valueOffset: 30, documentLength: 120, selection: { anchor: 34, focus: 37 } }}
          onTextInput={() => {}} onComposition={() => {}} onTextCommand={() => {}} style={{ width: 400, height: 200 }}>
          <Text style={{ whiteSpace: "pre", fontFamily: "monospace" }}>one</Text>
          <Text style={{ whiteSpace: "pre", fontFamily: "monospace" }}>two</Text>
        </Column>
        <View id="viewer" textClient={{ readOnly: true }} />
      </Column>
    ),
  },
});
