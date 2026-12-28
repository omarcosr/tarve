import { Button, Column, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("View", {
  base: () => <View><Text>a</Text><Text>b</Text><Text>c</Text></View>,
  scenarios: {
    layout: () => (
      <View id="box" gap={8} padding={{ top: 4, left: 12 }} flex={1} align="center" justify="between" style={{ background: "#f4f4f5", radius: 6, borderWidth: 1, borderColor: "#d4d4d8", hover: { background: "#e4e4e7" }, focusVisible: { outlineWidth: 2 } }}>
        <Text>first</Text>
        <View style={{ width: 20, height: 20, background: "#ff0000", first: { radius: 4 }, last: { opacity: 0.5 } }} />
        <Text style={{ flex: 1 }}>grows</Text>
      </View>
    ),
    // go/parity/fixtures.tsx interactivity: disabled subtrees, inert, focus within.
    interactivity: () => (
      <View id="form" disabled disableAutoDimming onFocusEnter={() => {}} onFocusLeave={() => {}}>
        <Button id="save">Save</Button>
        <View id="aside" inert><Text>hidden</Text></View>
      </View>
    ),
    // go/parity/fixtures.tsx filters.
    filters: () => (
      <Column>
        <View id="order" style={{ filter: "sepia(50%) blur(4px) hue-rotate(0.25turn) drop-shadow(1px 2px 3px rgba(255, 0, 0, 0.5)) opacity(.5)" }} />
        <View id="colours" style={{ filter: "grayscale() invert(1) brightness(120%) contrast(0.8) saturate(2) hue-rotate(-90deg)", hover: { filter: "grayscale(0)" } }} />
        <View id="legacy" style={{ filter: "drop-shadow(0 2px 6px #00000080) blur(2px)" }} />
        <View id="none" style={{ filter: "blur(0) " }} />
        <View id="backdrop" style={{ backdropFilter: "blur(10px) grayscale(1) brightness(80%)" }} />
        <View id="saturate" style={{ backdropFilter: "saturate(1.5)" }} />
        <View id="current" style={{ filter: "drop-shadow(1px 2px) drop-shadow(0 1px 2px CurrentColor)", focus: { filter: "drop-shadow(0 0 4px)" } }} />
        <View id="ordered" style={{ backdropFilter: "brightness(2) blur(8px) sepia(1)", hover: { backdropFilter: "blur(6px) blur(8px) invert(1)" } }} />
        <View id="beforeBlur" style={{ backdropFilter: "saturate(2) blur(4px)" }} />
      </Column>
    ),
    // go/parity/fixtures.tsx aria: roles, states, id relations (the comparator maps them), virtual nodes.
    aria: () => (
      <Column>
        <View id="nav" role="navigation" aria-label="Main">
          <Button id="menu" aria-expanded="false" aria-haspopup="menu" aria-controls="menu-list">Menu</Button>
        </View>
        <div id="status" role="status" aria-live="polite" aria-atomic aria-busy={false}><Text>Saved</Text></div>
        <View id="chart" role="img" aria={{ label: "Sales", nodes: [{ id: "bar-1", role: "button", label: "January", x: 0, y: 0, width: 10, height: 40, actions: ["click"] }] }}
          aria-describedby="status nav" aria-level="2" onAccessibleAction={() => {}} />
      </Column>
    ),
    // go/parity/fixtures.tsx motion: layout animation, springs, cubic-bezier and steps easings.
    motion: () => (
      <Column>
        {["a", "b"].map(key => (
          <View key={key} id={`tile-${key}`} layout style={{ height: 40, transition: { layout: { easing: { type: "spring", stiffness: 300, damping: 20 } } } }}>
            <Text>{key}</Text>
          </View>
        ))}
        <View id="eased" style={{ transition: { width: { duration: 300, easing: "cubic-bezier(0.34, 1.56, 0.64, 1)" }, opacity: { duration: 200, easing: "steps(4, jump-end)" }, transform: { easing: { type: "spring", duration: 400, bounce: 0.2 } } } }} />
      </Column>
    ),
  },
});
