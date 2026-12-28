import { Row, Surface } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Surface", {
  base: () => <Surface />,
  scenarios: {
    surfaces: () => <Row><Surface id="frames" frames style={{ width: 100, height: 100 }} onSurface={() => {}} /><Surface id="nat" native focusable autoFocus /></Row>,
  },
});
