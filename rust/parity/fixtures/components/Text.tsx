import { Button, Column, computed, signal, Text, View } from "@tarve/core";
import { fire, fixture } from "../../lib/fixture";

export default fixture("Text", {
  base: () => <Text>sweep</Text>,
  scenarios: {
    // go/parity/fixtures.tsx inline.
    inline: () => (
      <Column>
        <Text size={15}>Plain <strong>bold <em>both</em></strong> and <a href="https://example.com">a link</a>, <code>code()</code>, x<sup>2</sup>, <mark>marked</mark>.<br />Next   line <span style={{ color: "#ff0000" }} onClick={() => {}}>clickable</span> <small>small</small> <del>gone</del> <u>under</u> <abbr title="t">abbr</abbr></Text>
        <Text style={{ whiteSpace: "pre-line" }}>{"keep\n  lines   here\nsecond"}</Text>
        <Text style={{ textTransform: "uppercase" }}>shout this</Text>
        <Text style={{ textTransform: "capitalize" }}>every word here <strong>bold one</strong></Text>
        <Text style={{ whiteSpace: "pre" }}>{"  pre  kept "}</Text>
        <View style={{ wordBreak: "keep-all", overflowWrap: "break-word", textIndent: 12 }}>
          <Text>inherits <code style={{ background: "#eeeeee", padding: { left: 4, right: 4 }, radius: 4, textDecoration: "underline", textDecorationColor: "#ff0000", textDecorationThickness: 2, textUnderlineOffset: 3 }}>chip</code></Text>
        </View>
        <Text color="#2563eb" size={20} weight={700}>props</Text>
      </Column>
    ),
    // go/parity/fixtures.tsx rtl.
    rtl: () => (
      <Column>
        <View style={{ textDirection: "rtl", textAlign: "start", padding: 4, paddingInlineStart: 12, borderInlineEndWidth: 2, borderStartStartRadius: 6, rtl: { background: "#eeeeee" }, ltr: { background: "#111111" } }}>
          <Text style={{ textAlign: "match-parent", marginInlineEnd: 8 }}>שלום</Text>
          <View style={{ textDirection: "ltr", insetInlineStart: 3 }}><Text>ltr</Text></View>
          <Text>a <span style={{ rtl: { fontWeight: 700 }, ltr: { fontStyle: "italic" }, paddingInlineStart: 6 }}>b</span></Text>
          <View style={{ width: 10, height: 10, hover: { opacity: 0.8 } }} />
          <View style={{ width: 10, height: 10, groupActive: { opacity: 0.6 } }} />
        </View>
        <div dir="rtl" style={{ display: "flex" }}><span>html</span></div>
        <View style={{ marginInlineStart: 5, ltr: { opacity: 0.5 } }} />
      </Column>
    ),
    // A signal bound to text, and text derived from it.
    bound: {
      render: () => {
        const count = signal(1);
        return (
          <Column>
            <Text id="n">{count}</Text>
            <Text id="twice">{computed(() => count.value * 2)}</Text>
            <Text id="label">Count: {count}</Text>
            <Button id="more" onClick={() => { count.value += 1; }}>More</Button>
          </Column>
        );
      },
      steps: [fire("more", "onClick"), fire("more", "onClick")],
    },
  },
});
