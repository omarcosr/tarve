import { Button, Column, Text, TitleBar } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("TitleBar", {
  base: () => <TitleBar title="Title" />,
  sweep: { split: true },
  scenarios: {
    // A window holds one title bar.
    glass: () => <TitleBar title="Glass" glass appearance="dark" style={{ radius: 12 }} />,
    full: () => (
      <Column>
        <TitleBar title="Full" height={40} leading={<Text>L</Text>} actions={<Button size="sm">Act</Button>} showMinimize showMaximize showClose={false} onBack={() => {}} buttonStyle={{ padding: 4 }} />
        <Text>content</Text>
      </Column>
    ),
  },
});
