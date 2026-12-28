import { Column, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("u", {
  base: () => <u>sweep</u>,
  scenarios: {
    // Runs inside text: nested, between spaced words, styled, clickable, after a line break.
    inline: () => (
      <Column gap={4}>
        <Text size={15}>Plain <u>inside <em>nested</em> run</u>, then   spaced    text <u id="hit" style={{ color: "#ff0000", fontWeight: 700, textDecoration: "underline" }} onClick={() => {}}>clickable</u>.</Text>
        <p>In a paragraph: <u>run</u><br />after a break</p>
        <View style={{ fontFamily: "Georgia", fontSize: 18, foreground: "#333333" }}><Text>inherits <u weight={600}>the font</u></Text></View>
        <u size={11} color="#2563eb">loose at block level</u>
      </Column>
    ),
    rtl: () => <Text style={{ textDirection: "rtl" }}>שלום <u>עולם</u> end</Text>,
  },
});
