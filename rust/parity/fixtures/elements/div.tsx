import { Column, Text, darkTheme, Window } from "@tarve/core";
import { fixture, resize } from "../../lib/fixture";

export default fixture("div", {
  base: () => <div>box</div>,
  scenarios: {
    // go/parity/fixtures.tsx `variants`: first/last/odd/even, breakpoints, dark and hover.
    variants: {
      render: () => (
        <Window title="variants" width={900} height={600} theme={darkTheme}>
          <Column gap={4}>
            {[0, 1, 2, 3].map(i => (
              <div key={i} style={{ padding: 8, background: "#111111", first: { padding: { top: 20 } }, last: { background: "#222222" }, odd: { radius: 4 }, even: { radius: { topLeft: 9 } } }}>
                <Text style={{ fontSize: 12, sm: { fontSize: 13 }, md: { fontSize: 16 }, lg: { fontSize: 20 }, xl: { fontSize: 22 }, "2xl": { fontSize: 24 }, dark: { foreground: "#eeeeee", hover: { foreground: "#ffffff" } } }}>Row {i}</Text>
              </div>
            ))}
          </Column>
        </Window>
      ),
      steps: [resize(600, 500), resize(800, 500), resize(1100, 500), resize(1600, 500)],
    },
  },
});
