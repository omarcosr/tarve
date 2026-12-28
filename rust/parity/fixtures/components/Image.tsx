import { Image, Row } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Image", {
  base: () => <Image src="https://example.com/a.png" />,
  scenarios: {
    images: () => (
      <Row gap={8}>
        <Image src="https://example.com/a.png" width={64} height={64} fit="cover" />
        <Image src="https://example.com/missing.png" fallbackSrc="https://example.com/fallback.png" width={32} height={32} onError={() => {}} onLoad={() => {}} />
        <Image src="https://example.com/anim.gif" paused />
      </Row>
    ),
  },
});
