// The file services against the real system, through the native library: the standard
// directories exist, a file's and a file type's icons have pixels, and a temp file is shown in
// its folder and moved to the trash.
// - Windows: Explorer opens a window on the folder with the file selected (read back through
//   Shell.Application, then closed); the file leaves its folder for the Recycle Bin, where it is
//   found by the folder it was deleted from, then removed for good. On drives without a Recycle
//   Bin the file stays and the answer is an error, never a delete for good: a `subst` drive, and
//   an SMB share on \\localhost (one made for the smoke where the token may make shares, else the
//   drive's administrative share where it can be reached; when neither can, the smoke says so).
// - Linux: the file goes to the FreeDesktop home trash with its .trashinfo, then is removed from
//   it. Show in folder must answer without an error (a file manager on the session bus, else
//   xdg-open on the folder); its D-Bus call is checked against a fake file manager by
//   scripts/test-linux-session-bus.sh.
import { createApp, fileIcon, moveToTrash, showInFolder, standardDirectories, Window } from "@tarve/core";
import { strict as assert } from "node:assert";
import { existsSync, mkdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";

if (process.platform !== "win32" && process.platform !== "linux") {
  console.log(`smoke:files: the file services are Windows and Linux only; ${process.platform} answers { supported: false }`);
  process.exit(0);
}

const work = resolve("work/smoke-files");
mkdirSync(work, { recursive: true });
const name = `tarve-smoke-${process.pid}-${Date.now()}`;
const file = join(work, `${name}.txt`);
writeFileSync(file, "tarve");

/** Runs a Windows PowerShell script: its exit code, what it printed and its errors. */
async function powershellRun(script: string): Promise<{ code: number; out: string; err: string }> {
  const child = Bun.spawn(["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script], { stdout: "pipe", stderr: "pipe" });
  const [out, err, code] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
  return { code, out: out.trim(), err: err.trim() };
}

/** Runs a Windows PowerShell script that must succeed and returns what it printed. */
async function powershell(script: string): Promise<string> {
  const { code, out, err } = await powershellRun(script);
  assert.equal(code, 0, err);
  return out;
}

/** `moveToTrash` on `kept` (in a folder without a Recycle Bin) refuses and leaves it. */
async function refusedWithoutRecycleBin(kept: string, where: string) {
  writeFileSync(kept, "tarve");
  const refused = await moveToTrash(kept);
  assert.equal(refused.supported, true, JSON.stringify(refused));
  assert.match(refused.error ?? "", /^no Recycle Bin for this drive/, JSON.stringify(refused));
  assert.equal(readFileSync(kept, "utf8"), "tarve", `${kept} is still there`);
  console.log(`trash on ${where}: refused, the file stays (${refused.error})`);
}

const quote = (text: string) => `'${text.replaceAll("'", "''")}'`;

const app = createApp(() => <Window title="Files smoke" />, { headless: true, renderer: "cpu" });
await app.ready;
const timeout = setTimeout(() => { console.error("smoke:files timed out"); process.exit(1); }, 120_000);
try {
  const listed = await standardDirectories();
  assert.ok(listed.supported && listed.directories, JSON.stringify(listed));
  const directories = listed.directories!;
  for (const key of ["home", "temp", "config", "data", "cache"] as const) {
    assert.ok(statSync(directories[key]).isDirectory(), `${key}: ${directories[key]}`);
  }
  console.log("standard directories:", JSON.stringify(directories));

  for (const [options, size] of [[{ path: file, size: 48 }, 48], [{ extension: "txt", size: 16 }, 16]] as const) {
    const icon = await fileIcon(options);
    assert.ok(icon.supported && icon.icon, JSON.stringify({ options, icon }));
    const { rgba, width, height } = icon.icon!;
    assert.deepEqual([width, height, rgba.length], [size, size, size * size * 4]);
    assert.ok(rgba.some((value, index) => index % 4 === 3 && value > 0), "the icon has visible pixels");
  }
  console.log("icons: the file's at 48 px, .txt's at 16 px");

  const shown = await showInFolder(file);
  assert.deepEqual(shown, { supported: true });
  if (process.platform === "win32") {
    // The Explorer window on the folder, the file selected; closed once seen.
    const script = `$deadline = (Get-Date).AddSeconds(15)
while ((Get-Date) -lt $deadline) {
  foreach ($window in (New-Object -ComObject Shell.Application).Windows()) {
    try { $folder = $window.Document.Folder.Self.Path; $selected = @($window.Document.SelectedItems() | ForEach-Object { $_.Path }) } catch { continue }
    if ($folder -eq ${quote(work)} -and $selected -contains ${quote(file)}) { $window.Quit(); 'shown'; exit 0 }
  }
  Start-Sleep -Milliseconds 200
}
'not shown'`;
    assert.equal(await powershell(script), "shown", "an Explorer window shows the folder with the file selected");
    console.log("show in folder: Explorer showed", work, "with", file, "selected");
  } else {
    console.log("show in folder: answered", JSON.stringify(shown));
  }

  const trashed = await moveToTrash(file);
  assert.deepEqual(trashed, { supported: true });
  assert.ok(!existsSync(file), "the file left its folder");
  if (process.platform === "win32") {
    // ssfBITBUCKET (10): the Recycle Bin's items, by the folder they were deleted from.
    const script = `$bin = (New-Object -ComObject Shell.Application).Namespace(10)
$found = @($bin.Items() | Where-Object { $_.ExtendedProperty('System.Recycle.DeletedFrom') -eq ${quote(work)} -and $_.Name -like ${quote(`${name}*`)} })
foreach ($item in $found) { $recycled = $item.Path; Remove-Item -LiteralPath $recycled -Force; Remove-Item -LiteralPath (Join-Path (Split-Path $recycled) ((Split-Path $recycled -Leaf) -replace '^\\$R', '$I')) -Force -ErrorAction SilentlyContinue }
$found.Count`;
    assert.equal(await powershell(script), "1", "the Recycle Bin holds the file");
    console.log("trash: the file went to the Recycle Bin (removed from it again)");

    const substRoot = join(work, `subst-${name}`);
    mkdirSync(substRoot);
    const letter = [..."ZYXWVUTSRQPONMLKJIHG"].find(drive => !existsSync(`${drive}:\\`));
    assert.ok(letter, "a free drive letter for subst");
    const subst = (...args: string[]) => Bun.spawnSync(["subst", ...args], { stdout: "pipe", stderr: "pipe" });
    const mapped = subst(`${letter}:`, substRoot);
    assert.equal(mapped.exitCode, 0, `subst ${letter}: ${mapped.stdout.toString()}${mapped.stderr.toString()}`);
    try {
      await refusedWithoutRecycleBin(`${letter}:\\${name}.txt`, `subst drive ${letter}:`);
    } finally {
      subst(`${letter}:`, "/D");
      rmSync(substRoot, { recursive: true, force: true });
    }

    const shareRoot = join(work, `share-${name}`);
    mkdirSync(shareRoot);
    const share = `tarve-smoke-${process.pid}`;
    const made = await powershellRun(`New-SmbShare -Name ${quote(share)} -Path ${quote(shareRoot)} -FullAccess ([Security.Principal.WindowsIdentity]::GetCurrent().Name) -ErrorAction Stop | Out-Null`);
    const administrative = `\\\\localhost\\${shareRoot[0]}$${shareRoot.slice(2)}`;
    try {
      if (made.code === 0) await refusedWithoutRecycleBin(`\\\\localhost\\${share}\\${name}.txt`, `\\\\localhost\\${share}`);
      else if (existsSync(administrative)) await refusedWithoutRecycleBin(`${administrative}\\${name}.txt`, administrative);
      else console.log(`trash on a share: not checked; New-SmbShare failed (${made.err.split("\n")[0]}) and ${administrative} cannot be reached`);
    } finally {
      if (made.code === 0) await powershell(`Remove-SmbShare -Name ${quote(share)} -Force`);
      rmSync(shareRoot, { recursive: true, force: true });
    }
  } else {
    const data = process.env.XDG_DATA_HOME?.startsWith("/") ? process.env.XDG_DATA_HOME : join(homedir(), ".local/share");
    const trash = join(data, "Trash");
    const kept = join(trash, "files", `${name}.txt`);
    const info = join(trash, "info", `${name}.txt.trashinfo`);
    assert.equal(readFileSync(kept, "utf8"), "tarve");
    assert.match(readFileSync(info, "utf8"), new RegExp(`^\\[Trash Info\\]\\nPath=.*${name}\\.txt\\nDeletionDate=\\d{4}-\\d\\d-\\d\\dT\\d\\d:\\d\\d:\\d\\d\\n$`));
    rmSync(kept);
    rmSync(info);
    console.log("trash: the file went to", trash, "(removed from it again)");
  }
  const missing = await moveToTrash(file);
  assert.equal(missing.supported, true);
  assert.match(missing.error ?? "", /no such file or folder/);
  console.log("smoke:files passed");
} finally {
  clearTimeout(timeout);
  rmSync(file, { force: true });
  app.close();
  await app.closed;
}
process.exit(0);
