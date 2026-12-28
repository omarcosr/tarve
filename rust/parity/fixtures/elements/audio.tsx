import { Column } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("audio", {
  base: () => <audio src="https://example.com/a.mp3" />,
  scenarios: {
    // go/parity/fixtures.tsx audio.
    players: () => (
      <Column>
        <audio id="player" src="https://example.com/a.mp3" controls muted ariaLabel="Song" style={{ width: 400 }} />
        <audio id="silent" src="https://example.com/b.mp3" loop volume={0.5} playbackRate={1.5} />
      </Column>
    ),
  },
});
