// Controlled fields through the real native library (CPU renderer, hidden window), in a child
// process (one native app per process), on Bun, Node.js and txiki.js: what the user types while the
// app is still answering an earlier change stays, in order, with its selection and composition; the
// app's own values win. "While the app answers" is typing from inside its onChange, before the
// render that answers it.
import { expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { build } from "../../build";
import { hostBuildTarget, targetConfig } from "../../targets";
import { nativePath } from "../bridge/runtime";

const root = resolve(import.meta.dirname, "../../../..");
const cli = resolve(import.meta.dirname, "../../cli.ts");
// Unit-test jobs run before `build:native`; this test needs the built library.
const hasNative = (() => { try { return existsSync(nativePath()); } catch { return false; } })();
const node = Bun.which("node");
const nodeVersion = node ? Bun.spawnSync([node, "--version"]).stdout.toString().trim() : "";
const nodeSupported = /^v(?:2[7-9]|[3-9]\d)\.|^v26\.(?:1\d|[2-9]\d)\./.test(nodeVersion);
const txiki = process.env.TARVE_TXIKI ?? Bun.which("tjs");

const entry = (core: string) => `import { Button, Column, Input, Text, TextArea, View, Window, createTestRenderer } from "${core}/index.ts";
import { jsx } from "${core}/jsx-runtime.ts";
const values: Record<string, string> = {};
const heard: Record<string, string[]> = {};
/** What the user does while the app answers a value of a field. */
const ahead: Record<string, Record<string, () => void>> = {};
let heardOne = () => {};
const field = (id: string, transform: (value: string) => string) => ({
  id, value: values[id] ?? "",
  onChange: (next: string) => {
    (heard[id] ??= []).push(next);
    values[id] = transform(next);
    ahead[id]?.[next]?.();
    heardOne();
  },
});
const upper = (value: string) => value.toUpperCase();
const renderer = await createTestRenderer(() => jsx(Window, { width: 420, height: 640, children: jsx(Column, { children: [
  jsx(Input, field("upper", upper)),
  jsx(TextArea, { ...field("plain", value => value), placeholder: (values.plain ?? "").length + " letters" }),
  jsx(Input, field("select", upper)),
  jsx(Input, field("ime", upper)),
  jsx(Input, field("paste", upper)),
  jsx(Input, field("undo", upper)),
  jsx(Input, field("limit", value => value.slice(0, 3))),
  jsx(Input, { ...field("chat", value => value), onSubmit: () => { values.chat = ""; } }),
  jsx(Button, { id: "reset", onClick: () => { values.upper = ""; }, children: "Reset" }),
  (values.whole ?? "").length % 2 ? jsx(Text, { id: "badge", children: "odd" }) : jsx(View, { id: "badge" }),
  jsx(Input, field("whole", upper)),
] }) }), { headless: true, renderer: "cpu" });
const app = renderer.app;
const type = (text: string) => app.debug({ type: "input", action: "text", text });
const key = (text: string) => app.debug({ type: "input", action: "key", text });
const ime = (action: "imePreedit" | "imeCommit", text: string) => app.debug({ type: "input", action, text });
/** The field's text once native took everything sent so far. */
async function text(id: string): Promise<string | undefined> {
  app.flush();
  return (await renderer.inspect()).nodes.find(node => node.id === id)?.text;
}
/** Waits until the app heard \`count\` changes of \`id\`, at most 3 s (a lost edit never comes). */
async function heardFrom(id: string, count: number): Promise<string[]> {
  const deadline = Date.now() + 3000;
  while ((heard[id]?.length ?? 0) < count && Date.now() < deadline) {
    await new Promise<void>(resolve => { heardOne = resolve; setTimeout(resolve, 50); });
  }
  await text(id);
  return heard[id] ?? [];
}
/** The field's text once it shows \`expected\`, at most 3 s. */
async function settled(id: string, expected: string): Promise<string | undefined> {
  const deadline = Date.now() + 3000;
  let shown = await text(id);
  while (shown !== expected && Date.now() < deadline) {
    await new Promise(resolve => setTimeout(resolve, 20));
    shown = await text(id);
  }
  return shown;
}
async function focus(id: string): Promise<void> {
  app.focus(id);
  await renderer.waitFor(snapshot => snapshot.focused === id);
}
const result: Record<string, unknown> = {};

// Upper-cased by the app: "b" is typed while it answers "a", "c" while it answers "ab".
ahead.upper = { a: () => type("b"), ab: () => type("c") };
await focus("upper");
type("a");
result.upper = { heard: await heardFrom("upper", 3), text: await text("upper") };

// Taken as typed, but the placeholder changes with each value: the node goes again with it.
ahead.plain = { a: () => type("b"), ab: () => type("c") };
await focus("plain");
type("a");
result.plain = { heard: await heardFrom("plain", 3), text: await text("plain") };

// "b" typed and the caret moved left with Shift while the app answers "a".
ahead.select = { a: () => { type("b"); key("ShiftArrowLeft"); } };
await focus("select");
type("a");
const selectHeard = await heardFrom("select", 2);
result.select = { heard: selectHeard, text: await text("select"), selection: app.textField("select").selection() };

// A composition begun while the app answers "a" goes on over its answer and commits after it.
ahead.ime = { a: () => ime("imePreedit", "k") };
await focus("ime");
type("a");
await heardFrom("ime", 1);
ime("imeCommit", "k");
result.ime = { heard: await heardFrom("ime", 2), text: await text("ime") };

// A paste (insertText) while the app answers "a", then "d" typed while it answers that.
ahead.paste = { a: () => app.textField("paste").insertText("bc"), abc: () => type("d") };
await focus("paste");
type("a");
result.paste = { heard: await heardFrom("paste", 3), text: await text("paste") };

// Undo while the app answers what was typed.
ahead.undo = { a: () => type("b"), ab: () => key("Undo") };
await focus("undo");
type("a");
result.undo = { heard: await heardFrom("undo", 3), text: await text("undo") };

// Cut to three letters by the app, typed ahead past it.
ahead.limit = { a: () => type("b"), ab: () => type("c"), abc: () => type("d") };
await focus("limit");
type("a");
result.limit = { heard: await heardFrom("limit", 4), text: await text("limit") };

// The app's own values: cleared on Enter, and reset by a button.
await focus("chat");
type("hi");
await heardFrom("chat", 1);
key("Enter");
result.chat = await settled("chat", "");
const button = (await renderer.inspect()).nodes.find(node => node.id === "reset")!;
app.debug({ type: "input", action: "move", x: button.x + button.width / 2, y: button.y + button.height / 2 });
app.debug({ type: "input", action: "down" });
app.debug({ type: "input", action: "up" });
result.reset = await settled("upper", "");

// Each answer also turns the node before the field into another kind: the whole tree goes again.
ahead.whole = { a: () => type("b"), ab: () => type("c") };
await focus("whole");
type("a");
result.whole = { heard: await heardFrom("whole", 3), text: await text("whole") };

result.runtime = "Bun" in globalThis ? "bun" : "tjs" in globalThis ? "txiki" : "node";
console.log("RESULT " + JSON.stringify(result));
renderer.close();
await app.closed;
(globalThis as { process?: { exit(code: number): void } }).process?.exit(0);
`;

/** Runs the app above as `command` starts it from its file and returns what it reports. */
async function typedAheadResult(command: (file: string, directory: string) => Promise<string[]>): Promise<Record<string, unknown>> {
  const work = join(root, "work");
  mkdirSync(work, { recursive: true });
  const directory = mkdtempSync(join(work, "typed-ahead-native-"));
  try {
    const file = join(directory, "typed-ahead-native.ts");
    writeFileSync(file, entry(resolve(import.meta.dirname, "..").replaceAll("\\", "/")));
    const child = Bun.spawn(await command(file, directory), { cwd: root, stdout: "pipe", stderr: "pipe" });
    const timer = setTimeout(() => child.kill(), 60_000);
    const [output, errors] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
    clearTimeout(timer);
    const line = output.split("\n").find(text => text.startsWith("RESULT "));
    expect(line, errors).toBeDefined();
    return JSON.parse(line!.slice(7));
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}

const expected = {
  upper: { heard: ["a", "ab", "abc"], text: "ABC" },
  plain: { heard: ["a", "ab", "abc"], text: "abc" },
  select: { heard: ["a", "ab"], text: "AB", selection: { start: 1, end: 2, direction: "backward" } },
  ime: { heard: ["a", "Ak"], text: "AK" },
  paste: { heard: ["a", "abc", "abcd"], text: "ABCD" },
  undo: { heard: ["a", "ab", ""], text: "" },
  limit: { heard: ["a", "ab", "abc", "abcd"], text: "abc" },
  chat: "",
  reset: "",
  whole: { heard: ["a", "ab", "abc"], text: "ABC" },
};
const named = "letters typed while the app answers an earlier change stay, in order; the app's own values win";

// On macOS through tarve run, which gives its window the main thread (src/main-thread.ts).
test.skipIf(!hasNative)(`Bun: ${named}`, async () => {
  expect(await typedAheadResult(async file => process.platform === "darwin" ? [process.execPath, cli, "run", file] : [process.execPath, file])).toEqual({ ...expected, runtime: "bun" });
}, 90_000);

test.skipIf(!hasNative || !nodeSupported)(`Node.js: ${named}`, async () => {
  expect(await typedAheadResult(async file => [process.execPath, cli, "run", "--runtime", "node", file])).toEqual({ ...expected, runtime: "node" });
}, 120_000);

test.skipIf(!hasNative || !txiki)(`txiki.js: ${named}`, async () => {
  const suffix = targetConfig(hostBuildTarget()!).executableSuffix;
  expect(await typedAheadResult(async (file, directory) => [await build({ entrypoint: file, runtime: "txiki", outfile: join(directory, `typed-ahead${suffix}`), nativeLibrary: nativePath() })])).toEqual({ ...expected, runtime: "txiki" });
}, 300_000);
