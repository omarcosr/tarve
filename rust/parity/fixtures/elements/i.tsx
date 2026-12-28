import { Column, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("i", {
  base: () => <i>sweep</i>,
  scenarios: {
    // Runs inside text: nested, between spaced words, styled, clickable, after a line break.
    inline: () => (
      <Column gap={4}>
        <Text size={15}>Plain <i>inside <em>nested</em> run</i>, then   spaced    text <i id="hit" style={{ color: "#ff0000", fontWeight: 700, textDecoration: "underline" }} onClick={() => {}}>clickable</i>.</Text>
        <p>In a paragraph: <i>run</i><br />after a break</p>
        <View style={{ fontFamily: "Georgia", fontSize: 18, foreground: "#333333" }}><Text>inherits <i weight={600}>the font</i></Text></View>
        <i size={11} color="#2563eb">loose at block level</i>
      </Column>
    ),
    rtl: () => <Text style={{ textDirection: "rtl" }}>שלום <i>עולם</i> end</Text>,
  },
});
