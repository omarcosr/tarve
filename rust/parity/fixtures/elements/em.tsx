import { Column, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("em", {
  base: () => <em>sweep</em>,
  scenarios: {
    // Runs inside text: nested, between spaced words, styled, clickable, after a line break.
    inline: () => (
      <Column gap={4}>
        <Text size={15}>Plain <em>inside <strong>nested</strong> run</em>, then   spaced    text <em id="hit" style={{ color: "#ff0000", fontWeight: 700, textDecoration: "underline" }} onClick={() => {}}>clickable</em>.</Text>
        <p>In a paragraph: <em>run</em><br />after a break</p>
        <View style={{ fontFamily: "Georgia", fontSize: 18, foreground: "#333333" }}><Text>inherits <em weight={600}>the font</em></Text></View>
        <em size={11} color="#2563eb">loose at block level</em>
      </Column>
    ),
    rtl: () => <Text style={{ textDirection: "rtl" }}>שלום <em>עולם</em> end</Text>,
  },
});
