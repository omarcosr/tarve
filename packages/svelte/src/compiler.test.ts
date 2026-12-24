import { expect, test } from "bun:test";
import { build } from "esbuild";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { compileSvelte } from "./compiler";
import { sveltePlugin } from "./plugin";

test("compiles to the client runtime with resolved imports and build-time CSS", () => {
  const { code } = compileSvelte(
    '<script>import { onMount } from "svelte"; import Child from "./Child.svelte"; let n = $state(0); onMount(() => {});</script><p class="a">{n}</p><style>.a { gap: 2px }</style>',
    "App.svelte", {}, { resolve: specifier => specifier.startsWith(".") ? "/abs/" + specifier.slice(2) : "@resolved/" + specifier },
  );
  expect(code).toContain('"@resolved/@tarve/svelte/install"');
  expect(code).toContain('"@resolved/svelte"');
  expect(code).toContain("@resolved/svelte/internal/client'");
  expect(code).toContain('"/abs/Child.svelte"');
  expect(code).toContain('"declarations":[["gap","2px"]]');
  expect(code).not.toContain("innerHTML");
});

test("esbuild bundles components with Svelte's client runtime (Node.js and txiki builds)", async () => {
  const result = await build({
    stdin: { contents: 'import App from "./fixtures/Todos.svelte"; import { mount } from "./index.ts"; export { App, mount };', resolveDir: import.meta.dir, loader: "ts" },
    bundle: true, write: false, format: "esm", platform: "node", logLevel: "silent",
    external: ["@tarve/core", "@tarve/core/*"],
    plugins: [sveltePlugin({ onWarning: () => {} }) as never],
  });
  const code = result.outputFiles[0]!.text;
  expect(code).toContain("from_tree");
  expect(code).not.toContain("index-server.js");
  expect(code).not.toContain("is not available on the server");
  expect(code).not.toContain(join("src", "resolve.ts"));
});

test("@import finds packages and sheets beside, in order, under their layer and conditions", async () => {
  const root = mkdtempSync(join(tmpdir(), "tarve-import-"));
  try {
    const write = (path: string, text: string) => { mkdirSync(join(root, path, ".."), { recursive: true }); writeFileSync(join(root, path), text); };
    write("node_modules/@kit/theme/package.json", JSON.stringify({ exports: { ".": { style: "./dist/all.css" }, "./parts/*": "./dist/*.css" } }));
    write("node_modules/@kit/theme/dist/all.css", '@import "./deep.css"; .kit { gap: 1px }');
    write("node_modules/@kit/theme/dist/deep.css", ".deep { gap: 2px }");
    write("node_modules/@kit/theme/dist/one.css", ".one { gap: 3px }");
    write("src/near.css", ".near { gap: 4px }");
    const rulesOf = async (css: string) => {
      write("src/app.css", css);
      const warnings: string[] = [];
      const { outputFiles } = await build({
        entryPoints: [join(root, "src/app.css")], bundle: true, write: false, format: "esm", logLevel: "silent", external: ["*/css.ts"],
        plugins: [sveltePlugin({ onWarning: message => warnings.push(message) }) as never],
      });
      const registered: unknown[] = [];
      new Function("registerCss", outputFiles[0]!.text.replace(/^import .*$/gm, "").replace(/registerCss\d+\(/g, "registerCss("))((rules: { selector: string }[]) => registered.push(...rules));
      return { rules: registered as { selector: string; layer?: string; media?: string[] }[], warnings };
    };
    const plain = await rulesOf('@import "@kit/theme"; @import "@kit/theme/parts/one"; @import url("near.css"); .app { gap: 5px }');
    expect(plain.rules.map(rule => rule.selector)).toEqual([".deep", ".kit", ".one", ".near", ".app"]);
    const layered = await rulesOf('@import "@kit/theme" layer(kit) supports(display: grid) (width > 9px); @import "near.css"; @import "gone.css"; .app { gap: 5px }');
    expect(layered.rules.map(({ selector, layer, media }) => ({ selector, layer, media }))).toEqual([
      { selector: ".deep", layer: "kit", media: ["(width > 9px)"] }, { selector: ".kit", layer: "kit", media: ["(width > 9px)"] },
      { selector: ".near", layer: undefined, media: undefined }, { selector: ".app", layer: undefined, media: undefined },
    ]);
    expect(layered.warnings).toHaveLength(1);
    expect(layered.warnings[0]).toContain("gone.css");
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
