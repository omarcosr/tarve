import { Row } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("surface", {
  base: () => <surface />,
  scenarios: {
    surfaces: () => <Row gap={8}><surface id="frames" frames style={{ width: 100, height: 100 }} /><surface id="native" native focusable style={{ width: 50, height: 50 }} /></Row>,
  },
});
