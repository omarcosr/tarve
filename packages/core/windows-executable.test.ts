import { afterAll, expect, test } from "bun:test";
import { copyFileSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { brandWindowsExecutable, dependentLoadFlagsOffset, importedDlls, windowsDll } from "./windows-executable";

const root = mkdtempSync(join(tmpdir(), "tarve-windows-executable-"));
afterAll(() => rmSync(root, { recursive: true, force: true }));
const windows = process.platform === "win32";
const system32 = join(process.env.SystemRoot ?? "C:\\Windows", "System32");

test("API sets are Windows' own everywhere; off Windows nothing else can be told", () => {
  expect(windowsDll("api-ms-win-core-synch-l1-2-0.dll")).toBe(true);
  expect(windowsDll("EXT-MS-WIN-NTUSER-WINDOW-L1-1-0.DLL")).toBe(true);
  if (!windows) expect(windowsDll("kernel32.dll")).toBe(false);
});

test.if(windows)("Windows' own DLLs are told from ones it lacks", () => {
  expect(windowsDll("kernel32.dll")).toBe(true);
  expect(windowsDll("dwmapi.dll")).toBe(true);
  expect(windowsDll("tarve-not-a-windows-dll.dll")).toBe(false);
});

test.if(windows)("a branded executable with Windows' imports alone loads them from System32 alone", () => {
  const executable = join(root, "app.exe");
  copyFileSync(join(system32, "whoami.exe"), executable);
  const before = readFileSync(executable);
  expect(importedDlls(before)).toContain("kernel32.dll");
  expect(before.readUInt16LE(dependentLoadFlagsOffset(before)!)).toBe(0);
  brandWindowsExecutable(executable, { name: "App", version: "1.2.3", filename: "app.exe", systemImports: true });
  const after = readFileSync(executable);
  expect(after.readUInt16LE(dependentLoadFlagsOffset(after)!)).toBe(0x800);
  brandWindowsExecutable(executable, { name: "App", version: "1.2.3", filename: "app.exe" });
  const again = readFileSync(executable);
  // Branding again without it leaves what the executable has.
  expect(again.readUInt16LE(dependentLoadFlagsOffset(again)!)).toBe(0x800);
});
