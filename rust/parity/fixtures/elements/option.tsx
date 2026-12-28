import { fixture } from "../../lib/fixture";

export default fixture("option", {
  base: () => <select><option value="a">A</option></select>,
  scenarios: {
    options: () => <select open value="b"><option value="a">Apple</option><option value="b" disabled>Banana</option><option key="c" value="c">Cherry {3}</option></select>,
  },
});
