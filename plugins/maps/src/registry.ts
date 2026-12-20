// The app the maps plugin is installed in: a MapView without an `app` prop renders in it.
import { hostPluginTarget, type AppHandle, type PluginTarget } from "@tarve/core";

/** The plugin's platforms: Windows, Linux and Android. */
const SUPPORTED: readonly string[] = ["win32", "linux", "android"];

export class MapsUnsupportedError extends Error {
  constructor(target: string) {
    super(`@tarve/plugin-maps does not support ${target}: it runs on Windows, Linux and Android`);
    this.name = "MapsUnsupportedError";
  }
}

/** Throws MapsUnsupportedError on a target the plugin is not published for (macOS). */
export function assertSupported(target: PluginTarget | undefined = hostPluginTarget()): void {
  const platform = target?.split("-")[0];
  if (!platform || !SUPPORTED.includes(platform)) throw new MapsUnsupportedError(target ?? process.platform);
}

const apps: AppHandle[] = [];

export function installApp(app: AppHandle): () => void {
  apps.push(app);
  return () => {
    const index = apps.indexOf(app);
    if (index >= 0) apps.splice(index, 1);
  };
}

/** The app the plugin was installed in last (and still runs). */
export function installedApp(): AppHandle {
  const app = apps[apps.length - 1];
  if (!app) throw new Error("MapView needs @tarve/plugin-maps installed: createApp(View, { plugins: [maps] }), or pass its `app`");
  return app;
}
