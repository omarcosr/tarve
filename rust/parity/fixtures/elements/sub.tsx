import { Column, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("sub", {
  base: () => <sub>sweep</sub>,
  scenarios: {
    // Runs inside text: nested, between spaced words, styled, clickable, after a line break.
    inline: () => (
      <Column gap={4}>
        <Text size={15}>Plain <sub>inside <em>nested</em> run</sub>, then   spaced    text <sub id="hit" style={{ color: "#ff0000", fontWeight: 700, textDecoration: "underline" }} onClick={() => {}}>clickable</sub>.</Text>
        <p>In a paragraph: <sub>run</sub><br />after a break</p>
        <View style={{ fontFamily: "Georgia", fontSize: 18, foreground: "#333333" }}><Text>inherits <sub weight={600}>the font</sub></Text></View>
        <sub size={11} color="#2563eb">loose at block level</sub>
      </Column>
    ),
    rtl: () => <Text style={{ textDirection: "rtl" }}>שלום <sub>עולם</sub> end</Text>,
  },
});
