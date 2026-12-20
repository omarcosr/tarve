// Needs the plugin's native library: bun run build:plugin:video-render.
// node:test runs under `bun test` and `node --test` alike: one runner file for both runtimes.
// Node.js runs it bundled (scripts/runtimes-smoke.ts), as `tarve run --runtime node` bundles apps.
import { test } from "node:test";
import { scenarios } from "./scenarios";

for (const scenario of scenarios) test(scenario.name, { timeout: 120_000 }, scenario.run);
