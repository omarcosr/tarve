import { Column, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("dfn", {
  base: () => <dfn>sweep</dfn>,
  scenarios: {
    // Runs inside text: nested, between spaced words, styled, clickable, after a line break.
    inline: () => (
      <Column gap={4}>
        <Text size={15}>Plain <dfn>inside <em>nested</em> run</dfn>, then   spaced    text <dfn id="hit" style={{ color: "#ff0000", fontWeight: 700, textDecoration: "underline" }} onClick={() => {}}>clickable</dfn>.</Text>
        <p>In a paragraph: <dfn>run</dfn><br />after a break</p>
        <View style={{ fontFamily: "Georgia", fontSize: 18, foreground: "#333333" }}><Text>inherits <dfn weight={600}>the font</dfn></Text></View>
        <dfn size={11} color="#2563eb">loose at block level</dfn>
      </Column>
    ),
    rtl: () => <Text style={{ textDirection: "rtl" }}>שלום <dfn>עולם</dfn> end</Text>,
  },
});
