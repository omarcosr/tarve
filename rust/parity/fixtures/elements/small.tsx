import { Column, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("small", {
  base: () => <small>sweep</small>,
  scenarios: {
    // Runs inside text: nested, between spaced words, styled, clickable, after a line break.
    inline: () => (
      <Column gap={4}>
        <Text size={15}>Plain <small>inside <em>nested</em> run</small>, then   spaced    text <small id="hit" style={{ color: "#ff0000", fontWeight: 700, textDecoration: "underline" }} onClick={() => {}}>clickable</small>.</Text>
        <p>In a paragraph: <small>run</small><br />after a break</p>
        <View style={{ fontFamily: "Georgia", fontSize: 18, foreground: "#333333" }}><Text>inherits <small weight={600}>the font</small></Text></View>
        <small size={11} color="#2563eb">loose at block level</small>
      </Column>
    ),
    rtl: () => <Text style={{ textDirection: "rtl" }}>שלום <small>עולם</small> end</Text>,
  },
});
