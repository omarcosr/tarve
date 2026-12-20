// node:test runs under `bun test` and `node --test` alike: one runner file for both runtimes.
// Node.js runs it bundled (scripts/smoke-update-ui-runtimes.ts); txiki.js runs txiki.ts.
import { test } from "node:test";
import { scenarios } from "./scenarios";

for (const scenario of scenarios) test(scenario.name, scenario.run);
