import { Column, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("code", {
  base: () => <code>sweep</code>,
  scenarios: {
    // Runs inside text: nested, between spaced words, styled, clickable, after a line break.
    inline: () => (
      <Column gap={4}>
        <Text size={15}>Plain <code>inside <em>nested</em> run</code>, then   spaced    text <code id="hit" style={{ color: "#ff0000", fontWeight: 700, textDecoration: "underline" }} onClick={() => {}}>clickable</code>.</Text>
        <p>In a paragraph: <code>run</code><br />after a break</p>
        <View style={{ fontFamily: "Georgia", fontSize: 18, foreground: "#333333" }}><Text>inherits <code weight={600}>the font</code></Text></View>
        <code size={11} color="#2563eb">loose at block level</code>
      </Column>
    ),
    rtl: () => <Text style={{ textDirection: "rtl" }}>שלום <code>עולם</code> end</Text>,
  },
});
