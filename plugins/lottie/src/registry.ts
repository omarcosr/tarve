// The apps the plugin is installed in and its native library, opened the first time an app opens
// an animation: an app that never shows one never loads it.
import { hostPluginTarget, type AppHandle, type PluginTarget } from "@tarve/core";
import { attach, checkAbi, openAnimation, type LottieAnimation, type LottieLibrary, type OpenOptions } from "./native";

/** The plugin's platforms: Windows, Linux and Android. */
const SUPPORTED: readonly string[] = ["win32", "linux", "android"];

export class LottieUnsupportedError extends Error {
  constructor(target: string) {
    super(`@tarve/plugin-lottie does not support ${target}: it runs on Windows, Linux and Android`);
    this.name = "LottieUnsupportedError";
  }
}

/** Throws LottieUnsupportedError on a target the plugin is not published for (macOS). */
export function assertSupported(target: PluginTarget | undefined = hostPluginTarget()): void {
  const platform = target?.split("-")[0];
  if (!platform || !SUPPORTED.includes(platform)) throw new LottieUnsupportedError(target ?? `${process.platform}-${process.arch}`);
}

interface Installation {
  app: AppHandle;
  load(): LottieLibrary;
  /** The address of the app's `tarve_plugin_emit` (`ctx.emitAddress()`). */
  emitAddress(): bigint;
  library?: LottieLibrary;
  /** The library draws into the app's surfaces (`attach`). */
  attached: boolean;
  /** Its animations still open: closed with the app, before its library is. */
  animations: Set<LottieAnimation>;
}

const installations: Installation[] = [];

/**
 * Registers the app the plugin set up in; returns what its `onClosed` runs: the app's
 * animations close (they draw nothing more) and it is removed.
 */
export function installApp(app: AppHandle, load: () => LottieLibrary, emitAddress: () => bigint): () => void {
  const installation: Installation = { app, load, emitAddress, attached: false, animations: new Set() };
  installations.push(installation);
  return () => {
    for (const animation of [...installation.animations]) animation.close();
    const index = installations.indexOf(installation);
    if (index >= 0) installations.splice(index, 1);
  };
}

/** The app the plugin was installed in last (and still runs). */
export function installedApp(): AppHandle {
  const installation = installations.at(-1);
  if (!installation) throw new Error("<Lottie> needs @tarve/plugin-lottie installed: createApp(View, { plugins: [lottie] }), or pass its `app`");
  return installation.app;
}

/**
 * Opens an animation with the native library of `app`'s installation (an `openWindow` window's
 * handle: the last installation's), loading the library the first time. With `surfaces`, the
 * library is attached to the app's Tarve library, which its frames go to.
 */
export function openFor(app: AppHandle, source: Uint8Array, options: OpenOptions, surfaces = false): LottieAnimation {
  const installation = installations.find(entry => entry.app === app) ?? installations.at(-1);
  if (!installation) throw new Error("@tarve/plugin-lottie is not installed: createApp(View, { plugins: [lottie] })");
  if (!installation.library) {
    const library = installation.load();
    checkAbi(library);
    installation.library = library;
  }
  if (surfaces && !installation.attached) {
    attach(installation.library, installation.emitAddress());
    installation.attached = true;
  }
  const animation = openAnimation(installation.library, source, options, closed => installation.animations.delete(closed));
  installation.animations.add(animation);
  return animation;
}
