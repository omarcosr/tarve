// Needs the plugin's native library: bun run build:plugin:lottie.
// node:test runs under `bun test` and `node --test` alike: one runner file for both runtimes.
// Node.js runs it bundled (scripts/runtimes-smoke.ts), as `tarve run --runtime node` bundles apps.
import { test } from "node:test";
import { hostLibrary, scenarios } from "./scenarios";

const skip = hostLibrary() ? false : "the plugin's library is not built (bun run build:plugin:lottie)";
for (const scenario of scenarios) test(scenario.name, { skip, timeout: 60_000 }, scenario.run);
