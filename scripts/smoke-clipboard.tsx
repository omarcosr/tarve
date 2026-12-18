// app.clipboard through the real Windows clipboard: HTML, an image and files the app writes are
// read back by the app and by another process (PowerShell, as any app would paste them), what
// that process writes reaches the app's onChange and its reads (CF_HTML with fragment offsets
// past its data is refused), each write replaces what the clipboard held, and a sensitive write
// carries the formats that keep it out of clipboard history and cloud sync. Windows only; the text
// the clipboard held before is put back.
import { Text, Window, createApp } from "@tarve/core";
import { strict as assert } from "node:assert";
import { mkdirSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";

if (process.platform !== "win32") {
  console.log("smoke:clipboard drives the Windows clipboard; skipped on", process.platform);
  process.exit(0);
}
const work = resolve("work/smoke-clipboard");
mkdirSync(work, { recursive: true });
const files = [resolve(work, "first.txt"), resolve(work, "second file.txt")];
for (const file of files) writeFileSync(file, "tarve");

/** Runs a Windows PowerShell script (STA, as the clipboard needs) and returns its trimmed output. */
async function powershell(script: string): Promise<string> {
  // Progress records (modules loading for first use) would reach the redirected stderr.
  const child = Bun.spawn(["powershell.exe", "-NoProfile", "-STA", "-ExecutionPolicy", "Bypass", "-Command", `$ProgressPreference = 'SilentlyContinue'; ${script}`], { stdout: "pipe", stderr: "pipe" });
  const [out, err, code] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
  if (code !== 0 || err.trim()) throw new Error(`powershell failed (${code}): ${err.trim()}`);
  return out.trim();
}

/**
 * PowerShell defining `[Formats]`: `Read(name)`, the first 32-bit number a clipboard format holds
 * ("absent" without it), as Windows' exclusion formats are read; `Write(owner, name, bytes)`, the
 * clipboard replaced by those bytes in that format, as another app's raw clipboard calls would.
 */
const formats = `Add-Type -AssemblyName System.Windows.Forms; Add-Type @"
using System; using System.Runtime.InteropServices;
public static class Formats {
  [DllImport("user32.dll")] static extern bool OpenClipboard(IntPtr owner);
  [DllImport("user32.dll")] static extern bool CloseClipboard();
  [DllImport("user32.dll")] static extern bool EmptyClipboard();
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern uint RegisterClipboardFormat(string name);
  [DllImport("user32.dll")] static extern IntPtr GetClipboardData(uint format);
  [DllImport("user32.dll")] static extern IntPtr SetClipboardData(uint format, IntPtr memory);
  [DllImport("kernel32.dll")] static extern IntPtr GlobalAlloc(uint flags, UIntPtr size);
  [DllImport("kernel32.dll")] static extern IntPtr GlobalLock(IntPtr memory);
  [DllImport("kernel32.dll")] static extern bool GlobalUnlock(IntPtr memory);
  public static string Read(string name) {
    if (!OpenClipboard(IntPtr.Zero)) return "busy";
    try {
      IntPtr data = GetClipboardData(RegisterClipboardFormat(name));
      if (data == IntPtr.Zero) return "absent";
      IntPtr bytes = GlobalLock(data);
      try { return Marshal.ReadInt32(bytes).ToString(); } finally { GlobalUnlock(data); }
    } finally { CloseClipboard(); }
  }
  public static void Write(IntPtr owner, string name, byte[] data) {
    if (!OpenClipboard(owner)) throw new Exception("the clipboard is busy");
    try {
      EmptyClipboard();
      IntPtr memory = GlobalAlloc(2, (UIntPtr)data.Length);
      Marshal.Copy(data, 0, GlobalLock(memory), data.Length);
      GlobalUnlock(memory);
      if (SetClipboardData(RegisterClipboardFormat(name), memory) == IntPtr.Zero) throw new Exception("SetClipboardData failed");
    } finally { CloseClipboard(); }
  }
}
"@
`;
/** The exclusion formats a sensitive write carries: "0 0 0" when all three are there. */
const marks = () => powershell(`${formats}"$([Formats]::Read('ExcludeClipboardContentFromMonitorProcessing')) $([Formats]::Read('CanIncludeInClipboardHistory')) $([Formats]::Read('CanUploadToCloudClipboard'))"`);

const changes: string[] = [];
let step = "start";
/** Names the step under way, so a failure or a timeout says where it stopped. */
function at(name: string): void {
  step = name;
  console.log(`[smoke:clipboard] ${name}`);
}
setTimeout(() => {
  console.error(`smoke:clipboard timed out at ${step}; changes: ${changes.join(", ")}`);
  process.exit(1);
}, 120_000).unref();

const errors: string[] = [];
const app = createApp(() => <Window title="Tarve clipboard smoke"><Text>clipboard</Text></Window>, {
  headless: true,
  // The app takes the process's uncaught errors, so a failed check is printed here.
  onError: event => {
    errors.push(event.error.message);
    console.error(`smoke:clipboard failed at ${step} (${event.source}):`, event.error);
    if (event.source === "process") process.exit(1);
  },
});
app.onEvent(event => { if (event.type === "error") errors.push(event.message); });
await app.ready;
const clipboard = app.clipboard;
at("read the text held before");
const before = await clipboard.readText();

/** Called at the next change; the smoke's timeout ends a wait for one that never comes. */
const waiting: (() => void)[] = [];
const stop = clipboard.onChange(change => {
  changes.push(change.supported ? "change" : `unsupported: ${change.error}`);
  for (const resolve of waiting.splice(0)) resolve();
});
function nextChange(): Promise<void> {
  return new Promise(resolve => waiting.push(resolve));
}
/**
 * Runs one of the app's writes and waits for the change it makes, so that change is not taken for
 * the next external write's.
 */
async function write(run: () => Promise<void>): Promise<void> {
  const heard = nextChange();
  await run();
  await heard;
}
/** Runs `script` in another process, which writes the clipboard, and waits for the change it makes. */
async function externalWrite(what: string, script: string): Promise<void> {
  at(`external write: ${what}`);
  const heard = nextChange();
  await powershell(script);
  await heard;
  assert.ok(changes.every(change => change === "change"), `watching works: ${changes.join(", ")}`);
}

// HTML, with its plain-text alternative.
at("html");
await write(() => clipboard.writeHtml("<b>Tarve</b> smoke", { text: "Tarve smoke" }));
assert.equal(await clipboard.readHtml(), "<b>Tarve</b> smoke");
assert.equal(await clipboard.readText(), "Tarve smoke");
assert.match(await powershell("Get-Clipboard -TextFormatType Html | Out-String"), /<!--StartFragment-->\s*<b>Tarve<\/b> smoke\s*<!--EndFragment-->/);
assert.equal(await powershell("Get-Clipboard -Format Text | Out-String"), "Tarve smoke");
await externalWrite("Set-Clipboard -AsHtml", "Set-Clipboard -AsHtml -Value '<i>from PowerShell</i>'");
assert.match((await clipboard.readHtml())!, /<i>from PowerShell<\/i>/);
at("html without text");
await write(() => clipboard.writeHtml("<b>only HTML</b>"));
assert.equal(await clipboard.readHtml(), "<b>only HTML</b>");
assert.equal(await clipboard.readText(), undefined, "HTML without text leaves no plain text");
assert.equal(await powershell("Get-Clipboard -Format Text | Out-String"), "", "another app pastes no text");
// CF_HTML whose fragment offsets point past its data: the read fails, nothing past it is read.
await externalWrite("CF_HTML with offsets past its end", `${formats}[Formats]::Write((New-Object System.Windows.Forms.Form).Handle, 'HTML Format', [Text.Encoding]::UTF8.GetBytes("Version:0.9\`r\`nStartFragment:0001000000\`r\`nEndFragment:0001000016\`r\`n<html><body>short</body></html>"))`);
await assert.rejects(clipboard.readHtml(), /clipboard read html/, "fragment offsets past the data are refused");
assert.equal(await clipboard.readText(), undefined, "the app reads on after it");

// An image: two opaque pixels, red then blue.
at("image");
const rgba = new Uint8Array([255, 0, 0, 255, 0, 0, 255, 255]);
await write(() => clipboard.writeImage({ width: 2, height: 1, rgba }));
assert.deepEqual(await clipboard.readImage(), { width: 2, height: 1, rgba });
assert.equal(await clipboard.readHtml(), undefined, "an image replaces what the clipboard held");
const pasted = await powershell("Add-Type -AssemblyName System.Drawing; $i = Get-Clipboard -Format Image; $a = $i.GetPixel(0, 0); $b = $i.GetPixel(1, 0); \"$($i.Width)x$($i.Height) $($a.R),$($a.G),$($a.B) $($b.R),$($b.G),$($b.B)\"");
assert.equal(pasted, "2x1 255,0,0 0,0,255", "another app pastes the image");
assert.equal(await marks(), "absent absent absent", "a write that is not sensitive is not excluded");
at("sensitive image");
await write(() => clipboard.writeImage({ width: 2, height: 1, rgba }, { sensitive: true }));
assert.deepEqual(await clipboard.readImage(), { width: 2, height: 1, rgba });
assert.equal(await marks(), "0 0 0", "a sensitive image is excluded from monitoring, clipboard history and cloud sync");
await externalWrite("Clipboard.SetImage", "Add-Type -AssemblyName System.Windows.Forms, System.Drawing; $b = New-Object System.Drawing.Bitmap 1, 2; $b.SetPixel(0, 0, [System.Drawing.Color]::FromArgb(255, 0, 255, 0)); $b.SetPixel(0, 1, [System.Drawing.Color]::FromArgb(255, 255, 255, 0)); [System.Windows.Forms.Clipboard]::SetImage($b)");
const image = (await clipboard.readImage())!;
assert.deepEqual([image.width, image.height], [1, 2]);
assert.deepEqual([...image.rgba], [0, 255, 0, 255, 255, 255, 0, 255], "an opaque bitmap another app copied reads opaque, top row first");

// Files.
at("files");
await write(() => clipboard.writeFiles(files));
assert.deepEqual(await clipboard.readFiles(), files);
assert.equal(await clipboard.readImage(), undefined, "a file list replaces the image the clipboard held");
// Without -Raw, Windows PowerShell writes the FileInfo list as one object, which has no FullName.
assert.equal(await powershell("(Get-Clipboard -Format FileDropList -Raw) -join '|'"), files.join("|"));
await externalWrite("Set-Clipboard -Path", `Set-Clipboard -LiteralPath '${files[1]}'`);
assert.deepEqual(await clipboard.readFiles(), [files[1]]);

// A sensitive write: excluded from monitoring, history and cloud sync, as Windows reads it.
at("sensitive text");
await write(() => clipboard.writeText("tarve-secret", { sensitive: true }));
assert.equal(await clipboard.readText(), "tarve-secret");
assert.equal(await clipboard.readFiles(), undefined, "text replaces the file list the clipboard held");
assert.equal(await marks(), "0 0 0", "the write is excluded from monitoring, clipboard history and cloud sync");

// Another listener hears the next change; the removed one does not.
at("listener removed");
const heard = changes.length;
let heardByOther!: () => void;
const other = new Promise<void>(resolve => { heardByOther = resolve; });
const stopOther = clipboard.onChange(() => heardByOther());
stop();
await powershell("Set-Clipboard -Value 'unheard'");
await other;
assert.equal(changes.length, heard, "no change is heard once the listener is removed");
stopOther();

if (before !== undefined) await clipboard.writeText(before);
assert.deepEqual(errors, []);
app.close();
await app.closed;
console.log("smoke:clipboard passed");
process.exit(0);
