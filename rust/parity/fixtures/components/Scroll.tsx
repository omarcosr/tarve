import { Row, Scroll, Text, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Scroll", {
  base: () => <Scroll><Text>a</Text><Text>b</Text><Text>c</Text></Scroll>,
  scenarios: {
    // go/parity/fixtures.tsx layout: sticky, grid order and visibility inside a scroll area.
    layout: () => (
      <Scroll id="pane" style={{ height: 120 }} followTail speed={2}>
        <View id="head" style={{ position: "sticky", top: 0, background: "#111111" }}><Text>Head</Text></View>
        <View id="cells" style={{ display: "grid", columns: 3, autoFlow: "column dense" }}>
          <View id="late" style={{ order: 2, visibility: "hidden", transition: { visibility: { duration: 200 } } }} />
          <View id="shown" style={{ order: -1, visibility: "visible" }} />
        </View>
        <View id="foot" style={{ position: "sticky", bottom: 4, left: 2 }} />
      </Scroll>
    ),
    horizontal: () => (
      <Scroll id="strip" orientation="horizontal" style={{ width: 200, height: 40 }} onScroll={() => {}} onScrollPosition={() => {}}>
        <Row gap={4}>{[0, 1, 2, 3, 4, 5, 6, 7].map(i => <View key={i} style={{ width: 36, height: 30, shrink: 0, background: "#3f3f46" }} />)}</Row>
      </Scroll>
    ),
  },
});
