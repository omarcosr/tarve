import { fixture } from "../../lib/fixture";

export default fixture("legend", {
  base: () => <fieldset><legend>legend</legend></fieldset>,
  scenarios: {
    legend: () => <fieldset><legend style={{ fontWeight: 700 }}>Account</legend><input placeholder="name" /></fieldset>,
  },
});
