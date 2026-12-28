import { Column, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("cite", {
  base: () => <cite>sweep</cite>,
  scenarios: {
    // Runs inside text: nested, between spaced words, styled, clickable, after a line break.
    inline: () => (
      <Column gap={4}>
        <Text size={15}>Plain <cite>inside <em>nested</em> run</cite>, then   spaced    text <cite id="hit" style={{ color: "#ff0000", fontWeight: 700, textDecoration: "underline" }} onClick={() => {}}>clickable</cite>.</Text>
        <p>In a paragraph: <cite>run</cite><br />after a break</p>
        <View style={{ fontFamily: "Georgia", fontSize: 18, foreground: "#333333" }}><Text>inherits <cite weight={600}>the font</cite></Text></View>
        <cite size={11} color="#2563eb">loose at block level</cite>
      </Column>
    ),
    rtl: () => <Text style={{ textDirection: "rtl" }}>שלום <cite>עולם</cite> end</Text>,
  },
});
