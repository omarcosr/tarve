import { Avatar, Row } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Avatar", {
  base: () => <Avatar fallback="AB" />,
  scenarios: {
    avatars: () => <Row gap={4}><Avatar id="ava" fallback="AB" size={30} /><Avatar src="https://example.com/a.png" fit="cover" /></Row>,
  },
});
