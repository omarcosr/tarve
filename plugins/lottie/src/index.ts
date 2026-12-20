// @tarve/plugin-lottie: Lottie animations (Bodymovin JSON and .lottie archives) in Tarve apps.
//
//   import lottie, { Lottie } from "@tarve/plugin-lottie";
//   createApp(() => <Window><Lottie src="./loader.lottie" autoplay loop /></Window>, { plugins: [lottie] });
import { definePlugin, type AppHandle } from "@tarve/core";
import manifest from "../package.json" with { type: "json" };
import { LOTTIE_SYMBOLS, type LottieAnimation, type OpenOptions } from "./native";
import { assertSupported, installApp, installedApp, openFor } from "./registry";

const lottie = definePlugin({
  name: manifest.name,
  version: manifest.version,
  namespace: "lottie",
  tarvePluginApi: 1,
  root: import.meta.dirname,
  setup(ctx) {
    assertSupported(ctx.target);
    // The library opens with the app's first animation; its first <Lottie> attaches it to the app.
    ctx.onClosed(installApp(ctx.app, () => ctx.loadLibrary(LOTTIE_SYMBOLS), () => ctx.emitAddress()));
    return {};
  },
});

export default lottie;

/**
 * Opens an animation (JSON or `.lottie` bytes) to draw its frames yourself: `render(frame, width,
 * height, fit, rgba)`. Close it when done; the app closing closes it too.
 */
export function openLottie(source: Uint8Array, options: OpenOptions & { app?: AppHandle } = {}): LottieAnimation {
  assertSupported();
  const { app = installedApp(), ...open } = options;
  return openFor(app, source, open);
}

export { Lottie, type LottieController, type LottieProps } from "./lottie-view";
export { LottiePlayer, type FrameClock, type LottieDirection, type LottieLoop, type LottieSegment, type PlayerHooks, type PlayerOptions } from "./player";
export { LottieAnimation, type LottieFit, type LottieInfo, type LottieMarker, type LottieSlots, type LottieSlotValue, type OpenOptions } from "./native";
export { LottieUnsupportedError } from "./registry";
