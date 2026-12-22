import { expect, spyOn, test } from "bun:test";
import * as fs from "node:fs";
import { closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { lockFile } from "@tarve/core";
import { nativePath } from "../../core/src/bridge/runtime";
import { HOUR, readSettings, writeSettings } from "../src/settings";
import { createUpdater } from "../src/updater";

/** Without the native library there is no lockFile (CI runs this package's tests on the WebAssembly runtime alone). */
const nativeBuilt = (() => { try { return existsSync(nativePath()); } catch { return false; } })();

/** An updater that only keeps its settings in `path`. */
const updaterOf = (path: string) => createUpdater({ url: "https://updates.example.test/app/latest.json", publicKey: "key", settingsFile: path });

/** Runs `body` with `whileWaiting` run once at the first pause of a wait (Atomics.wait), as though it happened meanwhile. */
function meanwhile(whileWaiting: () => void, body: () => void): boolean {
  const wait = Atomics.wait;
  let ran = false;
  const spy = spyOn(Atomics, "wait").mockImplementation(((...args: Parameters<typeof Atomics.wait>) => {
    if (!ran) {
      ran = true;
      whileWaiting();
    }
    return wait(...args);
  }) as typeof Atomics.wait);
  try {
    body();
  } finally {
    spy.mockRestore();
  }
  return ran;
}

test.skipIf(!nativeBuilt)("a settings change made while another running copy of the app changes them keeps that copy's change", () => {
  const dir = mkdtempSync(join(tmpdir(), "tarve-update-ui-settings-"));
  const path = join(dir, "update-ui.json");
  const updater = updaterOf(path);
  // The other copy holds the settings: it read them and is about to write its own change.
  const other = lockFile(`${path}.lock`)!;
  const seen = readSettings(path);
  const otherWrites = () => {
    writeSettings(path, { ...seen, checkInterval: HOUR });
    other.release();
  };
  // A copy that did not wait for it is overwritten as the other one writes.
  if (!meanwhile(otherWrites, () => updater.setAutomaticChecks(false))) otherWrites();
  const kept = readSettings(path);
  rmSync(dir, { recursive: true, force: true });
  expect(kept).toEqual({ automaticChecks: false, checkInterval: HOUR });
});

test("a settings change is written while another program has the file open for a moment", () => {
  const dir = mkdtempSync(join(tmpdir(), "tarve-update-ui-settings-"));
  const path = join(dir, "update-ui.json");
  writeFileSync(path, JSON.stringify({ checkInterval: HOUR }));
  const updater = updaterOf(path);
  // Another running copy reading the file: Windows does not replace a file that is open.
  let reader: number | undefined = openSync(path, "r");
  const done = () => {
    if (reader !== undefined) closeSync(reader);
    reader = undefined;
  };
  try {
    meanwhile(done, () => updater.setAutomaticChecks(false));
  } finally {
    done();
  }
  const kept = readSettings(path);
  rmSync(dir, { recursive: true, force: true });
  expect(kept).toEqual({ checkInterval: HOUR, automaticChecks: false });
});

test("a settings change is written when the lock file beside the settings cannot be opened", () => {
  const dir = mkdtempSync(join(tmpdir(), "tarve-update-ui-settings-"));
  const path = join(dir, "update-ui.json");
  // As a read-only lock file or one another user owns, but a folder cannot be opened even by root.
  mkdirSync(`${path}.lock`);
  const reported: unknown[] = [];
  const spy = spyOn(console, "error").mockImplementation((...args: unknown[]) => { reported.push(args); });
  try {
    updaterOf(path).setAutomaticChecks(false);
  } finally {
    spy.mockRestore();
  }
  const kept = readSettings(path);
  rmSync(dir, { recursive: true, force: true });
  expect({ kept, reported }).toEqual({ kept: { automaticChecks: false }, reported: [] });
});

test("the settings writeSettings wrote survive a power cut right after it", () => {
  const dir = mkdtempSync(join(tmpdir(), "tarve-update-ui-settings-"));
  const path = join(dir, "update-ui.json");
  writeFileSync(path, JSON.stringify({ checkInterval: 1 }));
  // What a power cut keeps: a file's bytes once they were flushed, a rename once its folder was
  // flushed (Linux, macOS) or as it happens (Windows, where NTFS journals it).
  const disk = new Map<string, string | undefined>([[path, readFileSync(path, "utf8")]]);
  const renames: [string, string][] = [];
  const opened = new Map<number, string>();
  const rename = (from: string, to: string) => {
    disk.set(to, disk.get(from));
    disk.delete(from);
  };
  const { openSync, fsyncSync, renameSync } = fs;
  const spies = [
    spyOn(fs, "openSync").mockImplementation(((file: string, flags: string) => {
      const fd = openSync(file, flags);
      opened.set(fd, file);
      return fd;
    }) as typeof fs.openSync),
    spyOn(fs, "fsyncSync").mockImplementation((fd: number) => {
      fsyncSync(fd);
      const file = opened.get(fd)!;
      if (!statSync(file).isDirectory()) disk.set(file, readFileSync(file, "utf8"));
      else for (const [from, to] of renames) if (dirname(to) === file) rename(from, to);
    }),
    spyOn(fs, "renameSync").mockImplementation((from: fs.PathLike, to: fs.PathLike) => {
      renameSync(from, to);
      if (process.platform === "win32") rename(String(from), String(to));
      else renames.push([String(from), String(to)]);
    }),
  ];
  try {
    writeSettings(path, { automaticChecks: false, checkInterval: 7 });
  } finally {
    for (const spy of spies) spy.mockRestore();
  }
  const kept = disk.get(path);
  rmSync(dir, { recursive: true, force: true });
  expect(kept === undefined ? kept : JSON.parse(kept)).toEqual({ automaticChecks: false, checkInterval: 7 });
});
