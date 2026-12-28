// Bun compiles a .tsx file's JSX with the runtime that the nearest tsconfig.json or bunfig.toml
// names; with neither naming @tarve/core it uses React's, which keeps `class`/`className` as props
// instead of turning them into style, so the TSX side would not be tarve's.
import { existsSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { pathToFileURL } from "node:url";
import { inspect, isDeepStrictEqual } from "node:util";
import { jsx } from "../../../packages/core/src/jsx-runtime";
import { PARITY, ROOT } from "./project";

/** Stops the process unless the JSX element `jsxProbe` makes in a fixture file is what tarve's `jsx()` makes of it. */
export async function requireTarveJsx(): Promise<void> {
  const probe = join(PARITY, "fixtures", "helpers.tsx");
  let made: unknown;
  try { made = (await import(pathToFileURL(probe).href)).jsxProbe(); }
  catch (error) { made = error; }
  if (isDeepStrictEqual(made, jsx("div", { class: "p-2", children: "probe" }))) return;
  const what = made instanceof Error ? `importing it failed: ${made.message}` : `it made ${inspect(made, { depth: 2, breakLength: Infinity })}`;
  const names = (file: string) => {
    const at = join(ROOT, file);
    if (!existsSync(at)) return `${at} is missing`;
    const source = /jsxImportSource["']?\s*[:=]\s*["']([^"']+)["']/.exec(readFileSync(at, "utf8"))?.[1];
    return `${at} names ${source ? `jsxImportSource "${source}"` : "no jsxImportSource"}`;
  };
  console.error([
    `${relative(ROOT, probe).replaceAll("\\", "/")}: <div class="p-2">probe</div> did not go through tarve's jsx() (packages/core/src/jsx-runtime.ts); ${what}`,
    `Bun takes the JSX runtime from tsconfig.json ("jsx": "react-jsx", "jsxImportSource": "@tarve/core") or bunfig.toml (jsxImportSource): ${names("tsconfig.json")}; ${names("bunfig.toml")}.`,
    `Copy the checkout's root tsconfig.json (it also maps @tarve/* to packages/) into ${ROOT}: until then the static, reactive, matrix and event checks would compare another TSX.`,
  ].join("\n"));
  process.exit(1);
}
