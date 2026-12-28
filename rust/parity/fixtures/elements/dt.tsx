import { fixture } from "../../lib/fixture";

export default fixture("dt", {
  base: () => <dl><dt>term</dt><dd>definition</dd></dl>,
  scenarios: {
    terms: () => <dl><dt style={{ fontWeight: 700 }}>One</dt><dd>first</dd><dt>Two</dt><dd>second</dd></dl>,
  },
});
