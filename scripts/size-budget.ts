/**
 * Size budgets (.github/size-budget.json) for what CI builds: the host's native library per part
 * (the full library and each trimmed variant) and the @tarve/core tarball.
 *
 *   bun scripts/size-budget.ts --native full,core,rich    # native/<host>/… as `package.ts --parts` stages it
 *   bun scripts/size-budget.ts --package                  # dist/tarve-core-*.tgz from `bun run pack`
 *
 * Writes a table to GITHUB_STEP_SUMMARY (when set) and fails when a file is over its budget or a
 * checked file or budget is missing.
 */
import { appendFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { hostBuildTarget, targetConfig } from "../packages/core/targets";
import { nativeVariantPath } from "../packages/core/native-features";

const root = resolve(import.meta.dir, "..");
const { values } = parseArgs({ args: process.argv.slice(2), options: { native: { type: "string" }, package: { type: "boolean" } } });
if (!values.native === !values.package) throw new Error("usage: bun scripts/size-budget.ts --native <parts> | --package");
const budgets = await Bun.file(join(root, ".github/size-budget.json")).json() as {
  native: Record<string, Record<string, number>>;
  package: Record<string, number>;
};

const checks: { name: string; path: string; budget: number | undefined }[] = [];
if (values.native) {
  const target = hostBuildTarget();
  if (!target) throw new Error(`No native target for ${process.platform}-${process.arch}.`);
  const config = targetConfig(target);
  const directory = join(root, "native", config.nativeDirectory);
  for (const part of values.native.split(",").map(part => part.trim()).filter(Boolean)) {
    checks.push({
      name: `${config.nativeDirectory} ${part}`,
      path: part === "full" ? join(directory, config.nativeName) : nativeVariantPath(directory, part, config.nativeName),
      budget: budgets.native[config.nativeDirectory]?.[part],
    });
  }
} else {
  const tarballs = [...new Bun.Glob("tarve-core-*.tgz").scanSync({ cwd: join(root, "dist"), absolute: true })];
  if (tarballs.length !== 1) throw new Error(`Expected one dist/tarve-core-*.tgz, found ${tarballs.length}.`);
  checks.push({ name: "@tarve/core tarball", path: tarballs[0]!, budget: budgets.package["tarve-core"] });
}

const mib = (bytes: number) => `${(bytes / 1048576).toFixed(2)} MiB`;
const failures: string[] = [];
const lines = ["| file | bytes | budget | headroom |", "| --- | ---: | ---: | ---: |"];
for (const check of checks) {
  const file = Bun.file(check.path);
  if (!await file.exists()) {
    failures.push(`${check.name}: ${check.path} is missing`);
    continue;
  }
  if (check.budget === undefined) {
    failures.push(`${check.name}: no budget in .github/size-budget.json`);
    continue;
  }
  const headroom = check.budget - file.size;
  lines.push(`| ${check.name} | ${file.size} (${mib(file.size)}) | ${check.budget} (${mib(check.budget)}) | ${headroom}${headroom < 0 ? " :x:" : ""} |`);
  if (headroom < 0) failures.push(`${check.name} is ${file.size} bytes, ${-headroom} over its budget of ${check.budget} (.github/size-budget.json). Slim it down, or raise the budget in this change with the reason.`);
}

const markdown = ["## Size budget", "", ...lines, "", ...failures.map(line => `- :x: ${line}`), ""].join("\n");
if (process.env.GITHUB_STEP_SUMMARY) await appendFile(process.env.GITHUB_STEP_SUMMARY, markdown + "\n");
console.log(markdown);
for (const line of failures) console.log(`::error title=Size budget::${line}`);
if (failures.length) process.exit(1);
