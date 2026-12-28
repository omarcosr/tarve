import { Column, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("ins", {
  base: () => <ins>sweep</ins>,
  scenarios: {
    // Runs inside text: nested, between spaced words, styled, clickable, after a line break.
    inline: () => (
      <Column gap={4}>
        <Text size={15}>Plain <ins>inside <em>nested</em> run</ins>, then   spaced    text <ins id="hit" style={{ color: "#ff0000", fontWeight: 700, textDecoration: "underline" }} onClick={() => {}}>clickable</ins>.</Text>
        <p>In a paragraph: <ins>run</ins><br />after a break</p>
        <View style={{ fontFamily: "Georgia", fontSize: 18, foreground: "#333333" }}><Text>inherits <ins weight={600}>the font</ins></Text></View>
        <ins size={11} color="#2563eb">loose at block level</ins>
      </Column>
    ),
    rtl: () => <Text style={{ textDirection: "rtl" }}>שלום <ins>עולם</ins> end</Text>,
  },
});
