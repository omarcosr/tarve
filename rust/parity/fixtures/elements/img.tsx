import { Row } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("img", {
  base: () => <img src="https://example.com/a.png" />,
  scenarios: {
    images: () => (
      <Row gap={8}>
        <img src="https://example.com/a.png" style={{ width: 40, height: 40, objectFit: "contain" }} />
        <img src="https://example.com/spinner.gif" paused width={24} height={24} />
        <img src="https://example.com/b.jpg" fit="cover" width={64} height={32} />
      </Row>
    ),
  },
});
