import { fixture } from "../../lib/fixture";

export default fixture("dl", {
  base: () => <dl><dt>term</dt><dd>definition</dd></dl>,
  scenarios: {
    terms: () => <dl style={{ gap: 4 }}><dt>Tarve</dt><dd>Native UI</dd><dt>Rust</dt><dd>A language <strong>without GC</strong></dd></dl>,
  },
});
