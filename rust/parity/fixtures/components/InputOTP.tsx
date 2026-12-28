import { Column, InputOTP } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("InputOTP", {
  base: () => <InputOTP value="" />,
  sweep: { samples: { value: "12" } },
  uncovered: { pattern: "a RegExp literal has no mechanical view! form: the Rust runtime takes its own pattern type, checked by its own tests" },
  scenarios: {
    states: () => <Column><InputOTP id="otp" value="12" length={4} mask onValueChange={() => {}} /><InputOTP value="9" length={6} slotWidth={30} disabled /></Column>,
  },
});
