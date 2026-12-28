import { Glass, Text, TitleBar, View, Window } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Glass", {
  base: () => <Glass><Text>glass</Text></Glass>,
  scenarios: {
    // go/parity/fixtures.tsx glass.
    glass: () => (
      <Window title="glass" width={800} height={600} backdrop="blur">
        <TitleBar title="Glass" glass appearance="dark" style={{ radius: 12 }} />
        <Glass variant="tinted" tint="#3366ff40" radius={18} style={{ padding: 12 }}><Text>inside</Text></Glass>
        <Glass variant="clear" appearance="dark" merge="bar" shadow={false}><View style={{ width: 10, height: 10 }} /></Glass>
        <Glass material={{ blur: 20, saturate: 1.6, refraction: 4 }} blend={0.5}><Text>material</Text></Glass>
      </Window>
    ),
  },
});
