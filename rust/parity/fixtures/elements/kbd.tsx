import { Column, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("kbd", {
  base: () => <kbd>sweep</kbd>,
  scenarios: {
    // Runs inside text: nested, between spaced words, styled, clickable, after a line break.
    inline: () => (
      <Column gap={4}>
        <Text size={15}>Plain <kbd>inside <em>nested</em> run</kbd>, then   spaced    text <kbd id="hit" style={{ color: "#ff0000", fontWeight: 700, textDecoration: "underline" }} onClick={() => {}}>clickable</kbd>.</Text>
        <p>In a paragraph: <kbd>run</kbd><br />after a break</p>
        <View style={{ fontFamily: "Georgia", fontSize: 18, foreground: "#333333" }}><Text>inherits <kbd weight={600}>the font</kbd></Text></View>
        <kbd size={11} color="#2563eb">loose at block level</kbd>
      </Column>
    ),
    rtl: () => <Text style={{ textDirection: "rtl" }}>שלום <kbd>עולם</kbd> end</Text>,
  },
});
