import { Column, Pressable, signal, Text, View } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("Pressable", {
  base: () => <Pressable><Text>press</Text></Pressable>,
  scenarios: {
    // go/parity/fixtures.tsx pointer.
    pointer: () => (
      <Column>
        <Pressable id="pad" onClick={() => {}} onPointerDown={() => {}} onDoubleClick={() => {}}><Text>pad</Text></Pressable>
        <View id="canvas" onWheel={() => {}} onPointerCancel={() => {}} />
        <View id="up" onPointerUp={() => {}} />
        <Pressable id="sw" control={{ role: "switch", checked: false, label: "Mode" }} draggable onDragStart={() => {}}><Text>mode</Text></Pressable>
      </Column>
    ),
    press: {
      render: () => {
        const presses = signal(0);
        return <Column><Pressable id="p" onClick={() => { presses.value += 1; }}><Text>press me</Text></Pressable><Text>{presses}</Text></Column>;
      },
      steps: [fire("p", "onClick"), fire("p", "onClick"), fire("p", "onClick")],
    },
  },
});
