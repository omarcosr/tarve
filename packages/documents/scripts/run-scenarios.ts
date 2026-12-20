// scenarios.ts under one runtime, with the links scripts/smoke-documents-runtimes.ts made
// (TARVE_DOCUMENTS_FIXTURES): Bun, Node.js and a txiki.js executable run this file.
import { runScenarios } from "./scenarios";

const fixtures = process.env.TARVE_DOCUMENTS_FIXTURES;
if (!fixtures) throw new Error("TARVE_DOCUMENTS_FIXTURES is not set: run this through scripts/smoke-documents-runtimes.ts");
try {
  const { runtime, scenarios, checks } = await runScenarios(fixtures);
  console.log(`[documents ${runtime}] PASS ${scenarios} scenarios, ${checks} checks`);
  process.exit(0);
} catch (error) {
  console.error("[documents] FAIL", error);
  process.exit(1);
}
