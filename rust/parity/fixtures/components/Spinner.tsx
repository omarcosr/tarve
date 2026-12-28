import { Row, Spinner } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Spinner", {
  base: () => <Spinner />,
  scenarios: {
    spinners: () => <Row gap={4}><Spinner size={24} label="Busy" /><Spinner /></Row>,
  },
});
