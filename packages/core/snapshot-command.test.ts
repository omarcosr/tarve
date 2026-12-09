import { expect, test } from "bun:test";
import { resolve } from "node:path";
import { readAutomation } from "./src/app/automation";
import { snapshotEnvironment } from "./snapshot-command";

test("tarve snapshot defaults the PNG to the entry's name in the working directory and closes the app", () => {
  const { outfile, env } = snapshotEnvironment("examples/basic/basic.tsx", {});
  expect(outfile).toBe(resolve("basic.png"));
  expect(readAutomation([], env)).toEqual({ steps: [], snapshot: resolve("basic.png"), keep: false });
});

test("tarve snapshot ignores automation variables exported in the shell", () => {
  const { env } = snapshotEnvironment("app.tsx", {}, { TARVE_SCRIPT: "click:Old", TARVE_KEEP: "1", TARVE_INSPECT: "old.json", PATH: "bin" });
  expect(readAutomation([], env)).toEqual({ steps: [], snapshot: resolve("app.png"), keep: false });
  expect(env.PATH).toBe("bin");
});

test("tarve snapshot passes the script, node tree path and --keep to the app's automation", () => {
  const { env } = snapshotEnvironment("app.tsx", { outfile: "out/shot.png", script: "click:Save;key:Enter", tree: "tree.json", keep: true });
  expect(readAutomation([], env)).toEqual({
    steps: [{ kind: "click", text: "Save" }, { kind: "key", key: "Enter" }],
    snapshot: resolve("out/shot.png"),
    inspect: resolve("tree.json"),
    keep: true,
  });
});
