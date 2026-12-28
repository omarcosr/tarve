import { Column, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("strong", {
  base: () => <strong>sweep</strong>,
  scenarios: {
    // Runs inside text: nested, between spaced words, styled, clickable, after a line break.
    inline: () => (
      <Column gap={4}>
        <Text size={15}>Plain <strong>inside <em>nested</em> run</strong>, then   spaced    text <strong id="hit" style={{ color: "#ff0000", fontWeight: 700, textDecoration: "underline" }} onClick={() => {}}>clickable</strong>.</Text>
        <p>In a paragraph: <strong>run</strong><br />after a break</p>
        <View style={{ fontFamily: "Georgia", fontSize: 18, foreground: "#333333" }}><Text>inherits <strong weight={600}>the font</strong></Text></View>
        <strong size={11} color="#2563eb">loose at block level</strong>
      </Column>
    ),
    rtl: () => <Text style={{ textDirection: "rtl" }}>שלום <strong>עולם</strong> end</Text>,
  },
});
