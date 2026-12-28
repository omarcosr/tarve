import { Column, createRef, ErrorBoundary, Text } from "@tarve/core";
import { Labeled, Thrower } from "../helpers";
import { fixture } from "../../lib/fixture";

export default fixture("ErrorBoundary", {
  base: () => <ErrorBoundary fallback={<Text>failed</Text>}><Text>ok</Text></ErrorBoundary>,
  scenarios: {
    // go/parity/fixtures.tsx components.
    boundaries: () => (
      <Column>
        <Labeled label="first" />
        <ErrorBoundary fallback={<Text>failed</Text>} onError={() => {}}>
          <Text>before</Text>
          <Thrower />
        </ErrorBoundary>
        <ErrorBoundary fallback={<Text>unused</Text>}><Text ref={createRef()}>kept</Text></ErrorBoundary>
      </Column>
    ),
  },
});
