/** Loads the devtools (entry.ts). A Bun executable's build gives them a file of their own instead (bun-prebundle.ts). */
export function evaluateDevtools(): typeof import("./entry") {
  return require("./entry") as typeof import("./entry");
}
