import { Text } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("li", {
  base: () => <ul><li>item</li></ul>,
  scenarios: {
    items: () => <ol><li style={{ color: "#ff0000" }}>red</li><li>plain <em>em</em></li><li><Text>component child</Text></li></ol>,
  },
});
