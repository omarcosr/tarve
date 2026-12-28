import { Column, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("del", {
  base: () => <del>sweep</del>,
  scenarios: {
    // Runs inside text: nested, between spaced words, styled, clickable, after a line break.
    inline: () => (
      <Column gap={4}>
        <Text size={15}>Plain <del>inside <em>nested</em> run</del>, then   spaced    text <del id="hit" style={{ color: "#ff0000", fontWeight: 700, textDecoration: "underline" }} onClick={() => {}}>clickable</del>.</Text>
        <p>In a paragraph: <del>run</del><br />after a break</p>
        <View style={{ fontFamily: "Georgia", fontSize: 18, foreground: "#333333" }}><Text>inherits <del weight={600}>the font</del></Text></View>
        <del size={11} color="#2563eb">loose at block level</del>
      </Column>
    ),
    rtl: () => <Text style={{ textDirection: "rtl" }}>שלום <del>עולם</del> end</Text>,
  },
});
