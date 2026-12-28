import { Column, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("samp", {
  base: () => <samp>sweep</samp>,
  scenarios: {
    // Runs inside text: nested, between spaced words, styled, clickable, after a line break.
    inline: () => (
      <Column gap={4}>
        <Text size={15}>Plain <samp>inside <em>nested</em> run</samp>, then   spaced    text <samp id="hit" style={{ color: "#ff0000", fontWeight: 700, textDecoration: "underline" }} onClick={() => {}}>clickable</samp>.</Text>
        <p>In a paragraph: <samp>run</samp><br />after a break</p>
        <View style={{ fontFamily: "Georgia", fontSize: 18, foreground: "#333333" }}><Text>inherits <samp weight={600}>the font</samp></Text></View>
        <samp size={11} color="#2563eb">loose at block level</samp>
      </Column>
    ),
    rtl: () => <Text style={{ textDirection: "rtl" }}>שלום <samp>עולם</samp> end</Text>,
  },
});
