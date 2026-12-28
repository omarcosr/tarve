import { fixture } from "../../lib/fixture";

export default fixture("dd", {
  base: () => <dl><dt>term</dt><dd>definition</dd></dl>,
  scenarios: {
    terms: () => <dl><dt>One</dt><dd style={{ padding: { left: 20 } }}>indented</dd><dd>second definition</dd></dl>,
  },
});
