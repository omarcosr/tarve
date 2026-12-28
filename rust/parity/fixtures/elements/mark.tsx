import { Column, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("mark", {
  base: () => <mark>sweep</mark>,
  scenarios: {
    // Runs inside text: nested, between spaced words, styled, clickable, after a line break.
    inline: () => (
      <Column gap={4}>
        <Text size={15}>Plain <mark>inside <em>nested</em> run</mark>, then   spaced    text <mark id="hit" style={{ color: "#ff0000", fontWeight: 700, textDecoration: "underline" }} onClick={() => {}}>clickable</mark>.</Text>
        <p>In a paragraph: <mark>run</mark><br />after a break</p>
        <View style={{ fontFamily: "Georgia", fontSize: 18, foreground: "#333333" }}><Text>inherits <mark weight={600}>the font</mark></Text></View>
        <mark size={11} color="#2563eb">loose at block level</mark>
      </Column>
    ),
    rtl: () => <Text style={{ textDirection: "rtl" }}>שלום <mark>עולם</mark> end</Text>,
  },
});
