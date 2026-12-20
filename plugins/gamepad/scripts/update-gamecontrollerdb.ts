// Refreshes native/gamecontrollerdb.txt: the Linux entries of SDL_GameControllerDB
// (https://github.com/mdqinc/SDL_GameControllerDB, zlib license), which the evdev backend
// embeds to give controllers the W3C standard layout.
//   bun plugins/gamepad/scripts/update-gamecontrollerdb.ts [<commit>]
import { writeFileSync } from "node:fs";
import { join } from "node:path";

const repository = "mdqinc/SDL_GameControllerDB";
const commit = process.argv[2] ?? (await (await fetch(`https://api.github.com/repos/${repository}/commits/master`)).json() as { sha: string }).sha;
const source = await (await fetch(`https://raw.githubusercontent.com/${repository}/${commit}/gamecontrollerdb.txt`)).text();
const license = await (await fetch(`https://raw.githubusercontent.com/${repository}/${commit}/LICENSE`)).text();
// Entries keyed by a device GUID (SDL's own `xinput` default entry names no device).
const linux = source.split(/\r?\n/).filter(line => /^[0-9a-f]{32},/i.test(line) && line.includes("platform:Linux,"));
if (linux.length < 500) throw new Error(`only ${linux.length} Linux entries in ${commit}`);
const native = join(import.meta.dirname, "..", "native");
writeFileSync(join(native, "gamecontrollerdb.txt"), [
  `# SDL_GameControllerDB ${commit} (https://github.com/${repository}), zlib license: gamecontrollerdb.LICENSE.`,
  "# Altered: only the platform:Linux entries keyed by a device GUID are kept (scripts/update-gamecontrollerdb.ts).",
  ...linux,
  "",
].join("\n"));
writeFileSync(join(native, "gamecontrollerdb.LICENSE"), license);
console.log(`${linux.length} Linux entries from ${commit}`);
