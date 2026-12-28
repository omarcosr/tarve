import { Column } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("video", {
  base: () => <video src="https://example.com/a.mp4" />,
  scenarios: {
    players: () => (
      <Column>
        <video id="clip" src="https://example.com/a.mp4" controls fit="contain" style={{ width: 320, height: 180 }}
          subtitles={[{ src: "rust/parity/fixtures/assets/a.vtt", label: "English", language: "en" }]} subtitle={0} subtitleStyle={{ fontSize: 18 }} />
        <video id="bg" src="https://example.com/b.mp4" autoPlay muted loop />
      </Column>
    ),
  },
});
