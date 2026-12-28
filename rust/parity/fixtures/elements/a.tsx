import { Column, Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("a", {
  base: () => <a href="https://example.com">link</a>,
  scenarios: {
    links: () => (
      <Column gap={4}>
        <Text>Read <a href="https://example.com/docs">the docs</a> or <a href="https://example.com" style={{ color: "#16a34a", hover: { textDecoration: "underline" } }}>home</a>.</Text>
        <a href="https://example.com/off" disabled>disabled link</a>
        <a href="https://example.com/block" style={{ fontSize: 18 }}>block link</a>
      </Column>
    ),
  },
});
