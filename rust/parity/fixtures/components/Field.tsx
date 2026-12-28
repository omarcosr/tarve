import { Checkbox, Field, Input } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Field", {
  base: () => <Field label="Email"><Input /></Field>,
  scenarios: {
    field: () => (
      <Field id="email" label="Email" description="We never share it" error="Required" required disabled>
        <Input id="email-input" placeholder="you@example.com" />
        <Checkbox checked label="Remember" />
      </Field>
    ),
  },
});
