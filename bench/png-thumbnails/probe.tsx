import { setTimeout as sleep } from "node:timers/promises";
import { resolve } from "node:path";
import { Column, Image, Window, createApp, type Renderer } from "@tarve/core";

const scene = process.env.SCENE ?? "png8";
if (!/^(png8|png16|rgb8|rgb16|odd8)$/.test(scene)) throw new Error(`Unknown PNG scene: ${scene}`);
const fixture = resolve(process.env.PNG_FIXTURES ?? "work/png-perf/fixtures", `${scene}.png`);
const began = performance.now();
const app = createApp(() => <Window title="Tarve PNG benchmark" width={480} height={360}>
  <Column padding={16} flex={1}>
    <Image src={fixture} width={160} height={160} fit="contain" />
  </Column>
</Window>, { debug: true, renderer: (process.env.R ?? "cpu") as Renderer });
const errors: string[] = [];
app.onEvent(event => { if (event.type === "error") errors.push(event.message); });

try {
  await app.ready;
  const firstFrameMs = Math.round(performance.now() - began);
  const { native } = await app.stats();
  if (process.env.R === "cpu" && (native.images?.decodedMb ?? 0) <= 0) throw new Error("Image did not decode");
  if (errors.length) throw new Error(errors.join("\n"));
  if (process.env.AUDIT_CAPTURE_PATH) await app.capture(process.env.AUDIT_CAPTURE_PATH);
  console.log("@mark idle-start");
  await sleep(350);
  console.log("@mark busy-end");
  await sleep(350);
  console.log(JSON.stringify({ scene, firstFrameMs, imageDecodedMb: native.images?.decodedMb }));
} finally {
  app.close();
  await app.closed;
}
