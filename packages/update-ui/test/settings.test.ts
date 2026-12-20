import { expect, spyOn, test } from "bun:test";
import * as fs from "node:fs";
import { mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { writeSettings } from "../src/settings";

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
