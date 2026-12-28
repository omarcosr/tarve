import { Column, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("sup", {
  base: () => <sup>sweep</sup>,
  scenarios: {
    // Runs inside text: nested, between spaced words, styled, clickable, after a line break.
    inline: () => (
      <Column gap={4}>
        <Text size={15}>Plain <sup>inside <em>nested</em> run</sup>, then   spaced    text <sup id="hit" style={{ color: "#ff0000", fontWeight: 700, textDecoration: "underline" }} onClick={() => {}}>clickable</sup>.</Text>
        <p>In a paragraph: <sup>run</sup><br />after a break</p>
        <View style={{ fontFamily: "Georgia", fontSize: 18, foreground: "#333333" }}><Text>inherits <sup weight={600}>the font</sup></Text></View>
        <sup size={11} color="#2563eb">loose at block level</sup>
      </Column>
    ),
    rtl: () => <Text style={{ textDirection: "rtl" }}>שלום <sup>עולם</sup> end</Text>,
  },
});
