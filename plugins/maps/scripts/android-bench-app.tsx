// The Android app of android-bench.ts: the map bench (bench-core.tsx) over the host's demo tiles,
// which `adb reverse` brings to this port; its result goes to logcat as one "tarve-maps-bench" line.
import { ANDROID_BENCH_PORT, measureMap } from "./bench-core";

try {
  const tiles = { url: `http://127.0.0.1:${ANDROID_BENCH_PORT}/{z}/{x}/{y}.png`, attribution: "Demo tiles" };
  const measured = await measureMap(tiles, { frames: 600 });
  console.log(`tarve-maps-bench ${JSON.stringify({ result: "PASS", ...measured })}`);
} catch (error) {
  console.log(`tarve-maps-bench ${JSON.stringify({ result: "FAIL", error: error instanceof Error ? `${error.message}\n${error.stack}` : String(error) })}`);
}
