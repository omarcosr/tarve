import { Column, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("span", {
  base: () => <span>sweep</span>,
  scenarios: {
    // Runs inside text: nested, between spaced words, styled, clickable, after a line break.
    inline: () => (
      <Column gap={4}>
        <Text size={15}>Plain <span>inside <em>nested</em> run</span>, then   spaced    text <span id="hit" style={{ color: "#ff0000", fontWeight: 700, textDecoration: "underline" }} onClick={() => {}}>clickable</span>.</Text>
        <p>In a paragraph: <span>run</span><br />after a break</p>
        <View style={{ fontFamily: "Georgia", fontSize: 18, foreground: "#333333" }}><Text>inherits <span weight={600}>the font</span></Text></View>
        <span size={11} color="#2563eb">loose at block level</span>
      </Column>
    ),
    rtl: () => <Text style={{ textDirection: "rtl" }}>שלום <span>עולם</span> end</Text>,
  },
});
