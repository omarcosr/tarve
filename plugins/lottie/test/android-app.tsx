// The app scripts/android-smoke.ts launches on an emulator: it plays an animation in a <Lottie>,
// draws a frame of another into a buffer, then closes. It logs (adb logcat -s tarve:I):
//   tarve-lottie-android-shown <json>   frames the <Lottie> drew, and whether the buffer got pixels
//   tarve-lottie-android-closing        right before app.close()
//   tarve-lottie-android-closed         once app.closed resolved: the plugin's library is closed
import { Column, Text, Window, createApp } from "@tarve/core";
import lottie, { Lottie, openLottie } from "../src/index";
import busy from "../fixtures/busy.json" with { type: "json" };

let frames = 0;
const app = createApp(() => (
  <Window title="Lottie Android smoke">
    <Column style={{ padding: 24, gap: 6 }}>
      <Text>Lottie</Text>
      <Lottie src={busy} width={200} height={200} autoplay loop onFrame={() => frames++} />
    </Column>
  </Window>
), { plugins: [lottie] });
await app.ready;

const animation = openLottie(new TextEncoder().encode(JSON.stringify(busy)), { app });
const pixels = new Uint8Array(64 * 64 * 4);
animation.render(animation.info.first, 64, 64, "contain", pixels);
animation.close();

const deadline = Date.now() + 20_000;
while (frames < 10 && Date.now() < deadline) await new Promise(resolve => setTimeout(resolve, 50));
console.log(`tarve-lottie-android-shown ${JSON.stringify({ frames, drawn: pixels.some(value => value !== 0) })}`);
console.log("tarve-lottie-android-closing");
app.close();
await app.closed;
console.log("tarve-lottie-android-closed");
