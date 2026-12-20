// The @tarve/plugin-lottie example: a player with its controls, and the test animations side by
// side. Build the library first (bun run build:plugin:lottie), then from plugins/lottie:
//   bun run example
import { join } from "node:path";
import { Button, Column, Row, Text, Window, createApp, createRef } from "@tarve/core";
import lottie, { Lottie, type LottieController, type LottieInfo } from "@tarve/plugin-lottie";

const fixtures = join(import.meta.dirname, "../fixtures");
const player = createRef<LottieController>();
let info: LottieInfo | undefined;
let status = "";
let speed = 1;
let direction: 1 | -1 = 1;
let segment: string | null = null;
let accent: string | undefined;

function show(text: string): void {
  status = text;
  app.update();
}

function Example() {
  const control = player.current;
  return (
    <Window title="Lottie" width={760} height={560}>
      <Column padding={20} gap={14} flex={1}>
        <Row gap={20}>
          <Lottie
            ref={player}
            src={join(fixtures, "shapes.json")}
            width={240}
            autoplay
            loop
            speed={speed}
            direction={direction}
            segment={segment}
            slots={accent ? { accent } : {}}
            reducedMotionFrame="outro"
            style={{ background: "#f4f4f5", radius: 12 }}
            onLoad={loaded => { info = loaded; }}
            onLoop={loops => show(`loop ${loops}`)}
            onComplete={() => show("complete")}
            onError={error => show(`Error: ${error.message}`)}
          />
          <Column gap={8} flex={1}>
            <Text size={13}>{info ? `${info.width}×${info.height} · ${info.end - info.first} frames at ${info.fps} fps · markers ${info.markers.map(marker => marker.name).join(", ")}` : ""}</Text>
            <Row gap={8}>
              <Button onClick={() => control?.play()}>Play</Button>
              <Button variant="outline" onClick={() => control?.pause()}>Pause</Button>
              <Button variant="outline" onClick={() => control?.stop()}>Stop</Button>
              <Button variant="outline" onClick={() => control?.seekProgress(0.5)}>Seek 50%</Button>
            </Row>
            <Row gap={8}>
              <Button variant="outline" onClick={() => { speed = speed === 1 ? 2 : speed === 2 ? 0.5 : 1; }}>{`Speed ×${speed}`}</Button>
              <Button variant="outline" onClick={() => { direction = direction === 1 ? -1 : 1; }}>{direction === 1 ? "Forwards" : "Backwards"}</Button>
            </Row>
            <Row gap={8}>
              <Button variant="outline" onClick={() => { segment = null; }}>Whole</Button>
              <Button variant="outline" onClick={() => { segment = "intro"; }}>Marker intro</Button>
              <Button variant="outline" onClick={() => { segment = "outro"; }}>Marker outro</Button>
            </Row>
            <Row gap={8}>
              <Button variant="outline" onClick={() => { accent = accent === "#16a34a" ? undefined : "#16a34a"; }}>{accent ? "File's colour" : "Green slot"}</Button>
            </Row>
            <Text size={13}>{status}</Text>
          </Column>
        </Row>
        <Row gap={12}>
          {["gradient-trim", "matte-precomp", "repeater", "busy"].map(name => (
            <Column key={name} gap={4} align="center">
              <Lottie src={join(fixtures, `${name}.json`)} width={150} autoplay loop style={{ background: "#f4f4f5", radius: 8 }} />
              <Text size={12}>{name}</Text>
            </Column>
          ))}
        </Row>
      </Column>
    </Window>
  );
}

const app = createApp(Example, { plugins: [lottie] });
await app.closed;
