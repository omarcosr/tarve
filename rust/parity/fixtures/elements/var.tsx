import { Column, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("var", {
  base: () => <var>sweep</var>,
  scenarios: {
    // Runs inside text: nested, between spaced words, styled, clickable, after a line break.
    inline: () => (
      <Column gap={4}>
        <Text size={15}>Plain <var>inside <em>nested</em> run</var>, then   spaced    text <var id="hit" style={{ color: "#ff0000", fontWeight: 700, textDecoration: "underline" }} onClick={() => {}}>clickable</var>.</Text>
        <p>In a paragraph: <var>run</var><br />after a break</p>
        <View style={{ fontFamily: "Georgia", fontSize: 18, foreground: "#333333" }}><Text>inherits <var weight={600}>the font</var></Text></View>
        <var size={11} color="#2563eb">loose at block level</var>
      </Column>
    ),
    rtl: () => <Text style={{ textDirection: "rtl" }}>שלום <var>עולם</var> end</Text>,
  },
});
