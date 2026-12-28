import { Column, Diff } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Diff", {
  base: () => <Diff oldText="a" newText="b" />,
  sweep: { skip: { source: "exclusive with oldText/newText, which the base gives; the diffs scenario renders a source" } },
  scenarios: {
    diffs: () => (
      <Column>
        <Diff oldText={"a\nb"} newText={"a\nc"} />
        <Diff oldText={"one two"} newText={"one three"} wordDiff={false} maxLines={10} onLineClick={() => {}} />
        <Diff source={"--- a/x.txt\n+++ b/x.txt\n@@ -1 +1 @@\n-a\n+b\n"} collapsedPaths={["x.txt"]} onToggleFile={() => {}} onShowMore={() => {}} syntaxTheme={{ string: "#00aa00", constructor: "#888888" }} />
      </Column>
    ),
  },
});
