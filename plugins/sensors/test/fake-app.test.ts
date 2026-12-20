// The plugin in a real (headless) app with the fake sensors, through both native libraries.
// Needs Tarve's library (`bun run build:native`) and the plugin's (`bun run build:native` in
// plugins/sensors; `bun run test:plugins` builds it first) and fails without them;
// scripts/runtime-smoke.ts runs the same app on Node.js and txiki.js.
import { expect, test } from "bun:test";
import { join } from "node:path";
import { EXPECTED, runFakeApp } from "./expected";

test("the fake sensors reach an app's listeners through the plugin, batched and at each subscription's rate", async () => {
  expect(await runFakeApp([process.execPath, join(import.meta.dirname, "fake-app.tsx")])).toEqual(EXPECTED);
}, 90_000);
