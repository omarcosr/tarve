// End to end on a real window with a virtual controller (ViGEmBus on Windows, /dev/uinput on Linux
// as root or with write access to it; this installs neither): the plugin's library through each
// runtime's FFI, on Bun and in the Node.js and txiki.js executables `tarve build` makes (they embed
// the library), reports the controller, moves focus with the D-pad and the left stick, presses the
// focused button with A, rumbles with Y and sees the controller go; each runtime must print the
// same. Needs Tarve's native library (`bun run build:native`).
//   bun plugins/gamepad/smoke/smoke.ts [bun] [node] [txiki]
import { spawnSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { Lines, exited, is, steps, type PadState } from "./steps";

const plugin = resolve(import.meta.dir, "..");
const root = resolve(plugin, "../..");
const entry = join(plugin, "smoke/app.tsx");
const work = join(root, "work/gamepad-smoke");
const runtimes = process.argv.slice(2).length ? process.argv.slice(2) : ["bun", "node", "txiki"];
const exe = process.platform === "win32" ? ".exe" : "";

/** XInput button bits (native/tests/virtual/mod.rs). */
const bits = (state: PadState) => (state.a ? 0x1000 : 0) | (state.y ? 0x8000 : 0) | (state.dpadRight ? 0x0008 : 0);

function run(command: string[]): void {
  const result = spawnSync(command[0]!, command.slice(1), { cwd: root, stdio: "inherit" });
  if (result.status !== 0) throw new Error(`${command.join(" ")} exited with ${result.status}`);
}

/** One run of the app on `command` with a virtual controller; what it printed, step by step. */
async function drive(name: string, command: string[], virtualPad: string): Promise<string[]> {
  const helper = Bun.spawn([virtualPad], { stdin: "pipe", stdout: "pipe", stderr: "inherit" });
  const pad = new Lines("virtual pad", helper.stdout);
  const tell = (line: string) => {
    helper.stdin.write(line + "\n");
    void helper.stdin.flush();
  };
  let app: { kill(): void } | undefined;
  try {
    await pad.next("plug in", is("plugged"));
    const child = Bun.spawn(command, { cwd: root, stdout: "pipe", stderr: "inherit" });
    app = child;
    const lines = new Lines(name, child.stdout);
    const printed = await steps(lines, {
      async set(state) {
        tell(`set ${bits(state)} ${Math.round((state.stickX ?? 0) * 32767)} 0`);
        await pad.next("set", is("set"));
      },
      played: () => pad.next("the controller plays the rumble", line => line.startsWith("rumble ")),
      async unplug() {
        tell("unplug");
        await pad.next("unplug", is("unplugged"));
      },
      // Windows.Gaming.Input reads controllers only for the foreground window's process.
      front: process.platform === "win32" ? async window => {
        tell(`front ${window}`);
        await pad.next("the app's window comes to the front", is("front"));
      } : undefined,
      foreground: process.platform === "win32" ? async () => {
        tell("foreground");
        return (await pad.next("the foreground window", line => line.startsWith("foreground "))).slice("foreground ".length);
      } : undefined,
    });
    const code = await exited(child, name);
    if (code !== 0) throw new Error(`${name} exited with ${code}`);
    const extra = lines.unexpected();
    if (extra.length) throw new Error(`${name} printed more than the steps took: ${JSON.stringify(extra)}`);
    return printed;
  } finally {
    app?.kill();
    helper.kill();
  }
}

mkdirSync(work, { recursive: true });
run([process.execPath, join(plugin, "scripts/build-native.ts")]);
run(["cargo", "build", "--manifest-path", join(plugin, "native/Cargo.toml"), "--example", "virtual_pad"]);
const target = process.env.CARGO_TARGET_DIR ? resolve(process.env.CARGO_TARGET_DIR) : join(plugin, "native/target");
const virtualPad = join(target, "debug/examples", `virtual_pad${exe}`);

const commands: Record<string, string[]> = {};
for (const runtime of runtimes) {
  if (runtime === "bun") {
    commands.bun = [process.execPath, entry];
    continue;
  }
  if (runtime !== "node" && runtime !== "txiki") throw new Error(`Unknown runtime ${runtime}: bun, node or txiki`);
  const outfile = join(work, `gamepad-smoke-${runtime}${exe}`);
  run([process.execPath, join(root, "packages/core/cli.ts"), "build", entry, "--outfile", outfile, "--runtime", runtime]);
  commands[runtime] = [outfile];
}

let reference: string[] | undefined;
const failures: string[] = [];
for (const [name, command] of Object.entries(commands)) {
  try {
    const printed = await drive(name, command, virtualPad);
    console.log(`${name}: ${printed.join(" | ")}`);
    reference ??= printed;
    if (JSON.stringify(printed) !== JSON.stringify(reference)) failures.push(`${name} printed ${JSON.stringify(printed)}, ${runtimes[0]} ${JSON.stringify(reference)}`);
  } catch (error) {
    failures.push((error as Error).message);
  }
}
if (failures.length) {
  console.error(failures.join("\n"));
  process.exit(1);
}
console.log(`gamepad smoke: ${Object.keys(commands).join(", ")} drove the virtual controller alike`);
