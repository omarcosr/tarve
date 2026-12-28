import { Column, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("s", {
  base: () => <s>sweep</s>,
  scenarios: {
    // Runs inside text: nested, between spaced words, styled, clickable, after a line break.
    inline: () => (
      <Column gap={4}>
        <Text size={15}>Plain <s>inside <em>nested</em> run</s>, then   spaced    text <s id="hit" style={{ color: "#ff0000", fontWeight: 700, textDecoration: "underline" }} onClick={() => {}}>clickable</s>.</Text>
        <p>In a paragraph: <s>run</s><br />after a break</p>
        <View style={{ fontFamily: "Georgia", fontSize: 18, foreground: "#333333" }}><Text>inherits <s weight={600}>the font</s></Text></View>
        <s size={11} color="#2563eb">loose at block level</s>
      </Column>
    ),
    rtl: () => <Text style={{ textDirection: "rtl" }}>שלום <s>עולם</s> end</Text>,
  },
});
