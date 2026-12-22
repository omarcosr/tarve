// @tarve/plugin-sensors: accelerometer, gyroscope, magnetometer, light, orientation, proximity,
// step counter, compass and screen orientation, from the native library in ../native.
//
//   import sensorsPlugin, { sensorsClient } from "@tarve/plugin-sensors";
//   const app = createApp(View, { plugins: [sensorsPlugin] });
//   const sensors = sensorsClient(app);
//   const tilt = await sensors.subscribe("accelerometer", readings => { … }, { rateHz: 30 });
import { definePlugin, type AppHandle } from "@tarve/core";
import { SENSORS_ABI_VERSION, SENSORS_SYMBOLS } from "./native";
import { createSensors, type SensorsOptions } from "./sensors";
import type { Sensors } from "./types";

const ERROR_BYTES = 512;

/** The plugin with options; the default export is `createSensorsPlugin()`. */
export function createSensorsPlugin({ background = "pause" }: SensorsOptions = {}) {
  if (background !== "pause" && background !== "run") throw new TypeError(`@tarve/plugin-sensors: background must be "pause" or "run" (got ${String(background)})`);
  return definePlugin({
    name: "@tarve/plugin-sensors",
    version: "0.17.3",
    namespace: "sensors",
    tarvePluginApi: 1,
    root: import.meta.dirname,
    setup(ctx) {
      const sensors = createSensors({
        open() {
          // No paths: the library `tarve build` embedded, else package.json tarve.native for ctx.target.
          const { symbols } = ctx.loadLibrary(SENSORS_SYMBOLS);
          const abi = symbols.sensors_abi_version();
          if (abi !== SENSORS_ABI_VERSION) throw new Error(`@tarve/plugin-sensors: native ABI ${abi}, expected ${SENSORS_ABI_VERSION}`);
          if (symbols.sensors_init(ctx.emitAddress()) !== 0) throw new Error("@tarve/plugin-sensors: sensors_init failed");
          return {
            async availability() {
              for (let capacity = 4096; ;) {
                const out = new Uint8Array(capacity);
                const length = await symbols.sensors_availability(out, capacity);
                if (length === 0) throw new Error("@tarve/plugin-sensors: the native library could not list the sensors");
                if (length > 0) return new TextDecoder().decode(out.subarray(0, length));
                capacity = -length;
              }
            },
            async subscribe(kind, intervalUs, batchMs, permitted) {
              const error = new Uint8Array(ERROR_BYTES);
              const id = await symbols.sensors_subscribe(kind, intervalUs, batchMs, permitted ? 1 : 0, error, ERROR_BYTES);
              return id > 0 ? id : new TextDecoder().decode(error.subarray(0, -id));
            },
            async unsubscribe(id) {
              await symbols.sensors_unsubscribe(id);
            },
            pause: () => symbols.sensors_pause(),
            resume: () => symbols.sensors_resume(),
            shutdown: () => symbols.sensors_shutdown(),
          };
        },
        events: (channel, listener) => ctx.events(channel).on(listener),
        requestPermissions: names => ctx.app.requestPermissions(names),
        onLifecycleChange: listener => ctx.app.onLifecycleChange(listener),
        report: error => ctx.app.reportError(error, { source: "listener", event: "event:sensors.readings" }),
      }, background);
      // Before the plugin host closes the library: every sensor and thread stops first.
      ctx.onClosed(() => sensors.close());
      return {
        availability: () => sensors.availability(),
        subscribe: sensors.subscribe,
      };
    },
  });
}

export default createSensorsPlugin();

/** The sensors of an app with the plugin installed, typed per sensor kind. */
export function sensorsClient(app: Pick<AppHandle, "invoke">): Sensors {
  return {
    availability: () => app.invoke("sensors.availability"),
    subscribe: (kind, listener, options) => app.invoke("sensors.subscribe", kind, listener, options),
  };
}
