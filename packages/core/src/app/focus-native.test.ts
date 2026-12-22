// Press focus through the real native library (CPU renderer, hidden window), in a child process:
// one native app per process.
import { expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { nativePath } from "../bridge/runtime";

const root = resolve(import.meta.dirname, "../../../..");
// Unit-test jobs run before `build:native`; this test needs the built library.
const hasNative = (() => { try { return existsSync(nativePath()); } catch { return false; } })();
/** An app file on its own; on macOS through tarve run, which gives its window the main thread (src/main-thread.ts). */
const appCommand = (file: string) => process.platform === "darwin" ? [process.execPath, resolve(import.meta.dirname, "../../cli.ts"), "run", file] : [process.execPath, file];

const entry = (core: string) => `import { Combobox, createTestRenderer, Window } from "${core}/index.ts";
import { jsx } from "${core}/jsx-runtime.ts";
let open = true;
let query = "";
let value: string | undefined;
const renderer = await createTestRenderer(() => jsx(Window, { width: 400, height: 300, children: jsx(Combobox, {
  id: "fruit", open, query, value, options: [{ value: "a", label: "Apple" }, { value: "b", label: "Banana" }],
  // What closed the popup, for a failure's message.
  onOpenChange: (next: boolean) => { console.error("open " + next); open = next; },
  onQueryChange: (next: string) => { query = next; },
  onValueChange: (next: string) => { value = next; },
}) }), { headless: true, renderer: "cpu" });
const app = renderer.app;
app.onFocusChange(windowFocused => console.error("window focused " + windowFocused));
const focused = async () => (await renderer.inspect()).focused;
const pressAt = (x: number, y: number) => {
  app.debug({ type: "input", action: "move", x, y });
  app.debug({ type: "input", action: "down" });
  app.debug({ type: "input", action: "up" });
};
const result: Record<string, unknown> = {};
app.focus("fruit-input");
await renderer.waitFor(snapshot => snapshot.focused === "fruit-input");
const content = await renderer.getById("fruit-content").node();
const input = await renderer.getById("fruit-input").node();
// The popup's bottom padding (4 px), then the search icon left of the field (gap 6, icon 14).
pressAt(content.x + content.width / 2, content.y + content.height - 2);
result.padding = await focused();
pressAt(input.x - 13, input.y + input.height / 2);
result.icon = await focused();
await renderer.getById("fruit-input").fill("zzz");
const empty = await renderer.getById("fruit-empty").waitFor();
pressAt(empty.x + empty.width / 2, empty.y + empty.height / 2);
result.empty = await focused();
await renderer.getById("fruit-input").fill("");
await renderer.getById("fruit-option-b").waitFor();
await renderer.getById("fruit-option-b").click();
result.chosen = await renderer.waitFor(snapshot => snapshot.focused === "fruit-trigger" && value).catch(async () => ({ focused: await focused(), value }));
console.log("RESULT " + JSON.stringify(result));
renderer.close();
await app.closed;
process.exit(0);
`;

test.skipIf(!hasNative)("the Combobox popup keeps focus in its search field; choosing gives it to the trigger", async () => {
  const work = join(root, "work");
  mkdirSync(work, { recursive: true });
  const directory = mkdtempSync(join(work, "focus-native-"));
  try {
    const file = join(directory, "focus-native.ts");
    writeFileSync(file, entry(resolve(import.meta.dirname, "..").replaceAll("\\", "/")));
    const child = Bun.spawn(appCommand(file), { cwd: root, stdout: "pipe", stderr: "pipe" });
    const timer = setTimeout(() => child.kill(), 30_000);
    const [output, errors] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
    clearTimeout(timer);
    const line = output.split("\n").find(text => text.startsWith("RESULT "));
    expect(line, errors).toBeDefined();
    expect(JSON.parse(line!.slice(7))).toEqual({ padding: "fruit-input", icon: "fruit-input", empty: "fruit-input", chosen: "b" });
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}, 60_000);
