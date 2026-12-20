// txiki.js has no test runner: this entry (built with `tarve build --runtime txiki` by
// scripts/smoke-ui-extra-runtimes.ts) runs the scenarios in order and writes a JSON report to the
// path in its last argument.
import { writeFileSync } from "node:fs";
import { cleanup } from "@tarve/test";
import { scenarios } from "./scenarios";

const results: { name: string; error?: string }[] = [];
for (const scenario of scenarios) {
  try {
    await scenario.run();
    results.push({ name: scenario.name });
  } catch (error) {
    results.push({ name: scenario.name, error: error instanceof Error ? error.message : String(error) });
  } finally {
    cleanup();
  }
}
for (const result of results) console.log(`${result.error ? "FAIL" : "ok  "} ${result.name}${result.error ? `: ${result.error}` : ""}`);
writeFileSync(process.argv[process.argv.length - 1]!, JSON.stringify({ results }));
