import { Column, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("b", {
  base: () => <b>sweep</b>,
  scenarios: {
    // Runs inside text: nested, between spaced words, styled, clickable, after a line break.
    inline: () => (
      <Column gap={4}>
        <Text size={15}>Plain <b>inside <em>nested</em> run</b>, then   spaced    text <b id="hit" style={{ color: "#ff0000", fontWeight: 700, textDecoration: "underline" }} onClick={() => {}}>clickable</b>.</Text>
        <p>In a paragraph: <b>run</b><br />after a break</p>
        <View style={{ fontFamily: "Georgia", fontSize: 18, foreground: "#333333" }}><Text>inherits <b weight={600}>the font</b></Text></View>
        <b size={11} color="#2563eb">loose at block level</b>
      </Column>
    ),
    rtl: () => <Text style={{ textDirection: "rtl" }}>שלום <b>עולם</b> end</Text>,
  },
});
