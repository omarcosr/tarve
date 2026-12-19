import { afterAll, describe, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { gunzipSync } from "node:zlib";
import { createTar } from "./archive-formats";
import { readAr, readTar, readZip } from "./archive-readers";
import { debianPackageName, executableInfo, msixVersion, packageApp, parsePackageFormats } from "./package-installer";
import { encodePng } from "./src/png";

const decoder = new TextDecoder();
const root = mkdtempSync(join(tmpdir(), "tarve-package-"));
afterAll(() => rmSync(root, { recursive: true, force: true }));

// ---- fixtures -----------------------------------------------------------------

function elf(): Uint8Array {
  const bytes = new Uint8Array(4097).fill(0x41); // odd size: exercises ar padding
  bytes.set([0x7f, 0x45, 0x4c, 0x46, 2, 1, 1, 0], 0);
  new DataView(bytes.buffer).setUint16(18, 0x3e, true);
  return bytes;
}

function pe(): Uint8Array {
  const bytes = new Uint8Array(3000).fill(0x42);
  const view = new DataView(bytes.buffer);
  bytes.set([0x4d, 0x5a], 0);
  view.setUint32(0x3c, 0x80, true);
  bytes.set([0x50, 0x45, 0, 0], 0x80);
  view.setUint16(0x84, 0x8664, true);
  return bytes;
}

/** `bytes` as a Go build of a Tarve app: Go's build info and the go/tarve package's symbols in it. */
function goBuild(bytes: Uint8Array): Uint8Array {
  const out = bytes.slice();
  out.set(Buffer.from("\xff Go buildinf:", "latin1"), 0x400);
  out.set(Buffer.from("github.com/omarcosr/tarve/go/tarve.CreateApp"), 0x500);
  return out;
}

function project(name: string): string {
  const directory = join(root, name);
  mkdirSync(join(directory, "dist"), { recursive: true });
  const rgba = new Uint8Array(64 * 64 * 4).fill(200);
  writeFileSync(join(directory, "icon.png"), encodePng(rgba, 64, 64));
  writeFileSync(join(directory, "package.json"), JSON.stringify({
    name, version: "1.2.3", description: "Notes app", author: "Acme Inc. <dev@acme.test>",
    tarve: { name: "Acme Notes", icon: "icon.png", appId: "Acme.Notes" },
  }));
  return directory;
}

const MTIME = 1_700_000_000;

// ---- tests --------------------------------------------------------------------

describe("tarve package", () => {
  const linux = project("linux-app");
  const linuxExe = join(linux, "dist", "AcmeNotes");
  writeFileSync(linuxExe, elf());
  const windows = project("windows-app");
  const windowsExe = join(windows, "dist", "AcmeNotes.exe");
  writeFileSync(windowsExe, pe());

  test("reads the executable platform from its header", () => {
    expect(executableInfo(linuxExe)).toEqual({ platform: "linux", arch: "x64" });
    expect(executableInfo(windowsExe)).toEqual({ platform: "win32", arch: "x64" });
    const text = join(root, "not-an-exe.txt");
    writeFileSync(text, "hello");
    expect(() => executableInfo(text)).toThrow(/not a Linux/);
  });

  test("writes a .deb that parses back as ar + control/data tarballs", () => {
    const [artifact] = packageApp({ executable: linuxExe, format: "deb", categories: "Office;Utility", mtime: MTIME });
    expect(artifact!.path).toBe(join(linux, "dist", "acme-notes_1.2.3_amd64.deb"));
    const members = readAr(new Uint8Array(readFileSync(artifact!.path)));
    expect(members.map(member => member.name)).toEqual(["debian-binary", "control.tar.gz", "data.tar.gz"]);
    expect(decoder.decode(members[0]!.data)).toBe("2.0\n");

    const control = readTar(new Uint8Array(gunzipSync(members[1]!.data)));
    const controlFile = decoder.decode(control.find(entry => entry.path === "./control")!.data);
    expect(controlFile).toContain("Package: acme-notes\n");
    expect(controlFile).toContain("Version: 1.2.3\n");
    expect(controlFile).toContain("Architecture: amd64\n");
    expect(controlFile).toContain("Maintainer: Acme Inc.\n");
    expect(controlFile).toContain("Description: Notes app\n");
    expect(controlFile.endsWith("\n")).toBe(true);
    expect(control.find(entry => entry.path === "./postinst")!.mode).toBe(0o755);

    const data = readTar(new Uint8Array(gunzipSync(members[2]!.data)));
    const paths = data.map(entry => entry.path);
    expect(paths).toContain("./opt/acme-notes/");
    expect(paths).toContain("./usr/share/icons/hicolor/64x64/apps/");
    const exe = data.find(entry => entry.path === "./opt/acme-notes/AcmeNotes")!;
    expect(exe.type).toBe("0");
    expect(exe.mode).toBe(0o755);
    expect(exe.uname).toBe("root");
    expect(Buffer.from(exe.data).equals(Buffer.from(elf()))).toBe(true);
    const link = data.find(entry => entry.path === "./usr/bin/acme-notes")!;
    expect(link.type).toBe("2");
    expect(link.link).toBe("/opt/acme-notes/AcmeNotes");
    const desktop = decoder.decode(data.find(entry => entry.path === "./usr/share/applications/Acme.Notes.desktop")!.data);
    expect(desktop).toContain("Name=Acme Notes\n");
    expect(desktop).toContain("Exec=/usr/bin/acme-notes %U\n");
    expect(desktop).toContain("Icon=Acme.Notes\n");
    expect(desktop).toContain("StartupWMClass=Acme.Notes\n");
    expect(desktop).toContain("Categories=Office;Utility;\n");
    const icon = data.find(entry => entry.path === "./usr/share/icons/hicolor/64x64/apps/Acme.Notes.png")!;
    expect(icon.data[1]).toBe(0x50); // PNG signature

    const md5sums = decoder.decode(control.find(entry => entry.path === "./md5sums")!.data);
    expect(md5sums).toContain(`${createHash("md5").update(elf()).digest("hex")}  opt/acme-notes/AcmeNotes\n`);
    // Directories precede their contents (dpkg extracts in order).
    expect(paths.indexOf("./opt/")).toBeLessThan(paths.indexOf("./opt/acme-notes/AcmeNotes"));
  });

  test("writes a Linux .tar.gz with desktop entry and install script", () => {
    const [artifact] = packageApp({ executable: linuxExe, format: "tar", outDir: join(linux, "out"), mtime: MTIME });
    expect(artifact!.path).toBe(join(linux, "out", "acme-notes-1.2.3-linux-x64.tar.gz"));
    const entries = readTar(new Uint8Array(gunzipSync(readFileSync(artifact!.path))));
    expect(entries.map(entry => entry.path).sort()).toEqual([
      "acme-notes-1.2.3/", "acme-notes-1.2.3/Acme.Notes.desktop", "acme-notes-1.2.3/Acme.Notes.png",
      "acme-notes-1.2.3/AcmeNotes", "acme-notes-1.2.3/install.sh",
    ]);
    const install = entries.find(entry => entry.path.endsWith("install.sh"))!;
    expect(install.mode).toBe(0o755);
    expect(decoder.decode(install.data)).toContain('ln -sf "$app/"\'AcmeNotes\' "$bin/acme-notes"');
  });

  test("writes package.json jump-list tasks as desktop entry actions that start the app with their args (deb, tar)", () => {
    const tasks = project("tasks-app");
    const pkg = JSON.parse(readFileSync(join(tasks, "package.json"), "utf8"));
    const tricky = '$HOME "q" `x` C:\\new 100%\nline2';
    pkg.tarve.jumpList = { tasks: [{ title: "New window", args: ["--new"] }, { title: "Open 100% \"draft\"", args: ["--open", "a b", tricky] }] };
    writeFileSync(join(tasks, "package.json"), JSON.stringify(pkg));
    const executable = join(tasks, "dist", "AcmeNotes");
    writeFileSync(executable, elf());
    const [deb, tar] = packageApp({ executable, format: ["deb", "tar"], mtime: MTIME });
    const data = readTar(new Uint8Array(gunzipSync(readAr(new Uint8Array(readFileSync(deb!.path)))[2]!.data)));
    const debEntry = decoder.decode(data.find(entry => entry.path === "./usr/share/applications/Acme.Notes.desktop")!.data);
    expect(debEntry).toContain("Exec=/usr/bin/acme-notes %U\nIcon=Acme.Notes\n");
    expect(debEntry).toContain("Actions=task1;task2;\n");
    expect(debEntry).toContain("\n[Desktop Action task1]\nName=New window\nExec=/usr/bin/acme-notes \"--new\"\n");
    // Exec quoting (desktop entry spec): `"`, `` ` ``, `$` and `\` escaped inside quotes and `%` doubled, then
    // every backslash doubled for the key file's string escapes: `$` is `\\$`, a backslash `\\\\`.
    const trickyExec = '"\\\\$HOME \\\\"q\\\\" \\\\`x\\\\` C:\\\\\\\\new 100%%\\nline2"';
    expect(debEntry).toContain(`\n[Desktop Action task2]\nName=Open 100% "draft"\nExec=/usr/bin/acme-notes "--open" "a b" ${trickyExec}\n`);
    if (process.platform === "linux") {
      // GLib reads the entry as desktops do: the key file's string, its field codes, then shell quoting.
      const glib = spawnSync("python3", ["-c", [
        "import json, sys",
        "from gi.repository import GLib",
        "data = sys.stdin.read(); entry = GLib.KeyFile()",
        "entry.load_from_data(data, len(data.encode()), GLib.KeyFileFlags.NONE)",
        "parsed = GLib.shell_parse_argv(entry.get_string('Desktop Action task2', 'Exec').replace('%%', '%'))",
        "print(json.dumps(parsed[1] if isinstance(parsed, tuple) else parsed))",
      ].join("\n")], { input: debEntry, encoding: "utf8" });
      expect(glib.stderr).toBe("");
      expect(JSON.parse(glib.stdout)).toEqual(["/usr/bin/acme-notes", "--open", "a b", tricky]);
    }
    // The actions follow the main group.
    expect(debEntry.indexOf("[Desktop Action")).toBeGreaterThan(debEntry.indexOf("Terminal=false"));
    const entries = readTar(new Uint8Array(gunzipSync(readFileSync(tar!.path))));
    const tarEntry = decoder.decode(entries.find(entry => entry.path.endsWith("Acme.Notes.desktop"))!.data);
    expect(tarEntry).toContain("Exec=acme-notes %U\n");
    expect(tarEntry).toContain(`[Desktop Action task2]\nName=Open 100% "draft"\nExec=acme-notes "--open" "a b" ${trickyExec}\n`);
    // install.sh points every Exec at the installed executable and keeps what follows it.
    const install = decoder.decode(entries.find(entry => entry.path.endsWith("install.sh"))!.data);
    expect(install).toContain(`sed "s|^Exec=[^ ]*|Exec=\\"$app/AcmeNotes\\"|"`);
    if (process.platform === "linux") {
      const sed = spawnSync("sed", ["s|^Exec=[^ ]*|Exec=\"/home/u/.local/opt/acme-notes/AcmeNotes\"|"], { input: tarEntry, encoding: "utf8" });
      expect(sed.stdout).toContain("Exec=\"/home/u/.local/opt/acme-notes/AcmeNotes\" %U\n");
      expect(sed.stdout).toContain(`Exec="/home/u/.local/opt/acme-notes/AcmeNotes" "--open" "a b" ${trickyExec}\n`);
    }
    // No tasks, no actions.
    const plain = packageApp({ executable: linuxExe, format: "deb", outDir: join(linux, "plain"), mtime: MTIME })[0]!;
    const plainData = readTar(new Uint8Array(gunzipSync(readAr(new Uint8Array(readFileSync(plain.path)))[2]!.data)));
    expect(decoder.decode(plainData.find(entry => entry.path.endsWith(".desktop"))!.data)).not.toContain("Actions=");
  });

  test("rejects jump-list tasks without a title", () => {
    const bad = project("bad-tasks-app");
    const pkg = JSON.parse(readFileSync(join(bad, "package.json"), "utf8"));
    pkg.tarve.jumpList = { tasks: [{ args: ["--new"] }] };
    writeFileSync(join(bad, "package.json"), JSON.stringify(pkg));
    const executable = join(bad, "dist", "AcmeNotes");
    writeFileSync(executable, elf());
    expect(() => packageApp({ executable, format: "deb", mtime: MTIME })).toThrow(/tarve\.jumpList\.tasks\[0\] needs a "title"/);
  });

  test("writes a portable .zip whose files inflate back to the executable", () => {
    const [artifact] = packageApp({ executable: windowsExe, format: "zip", mtime: MTIME });
    expect(artifact!.path).toBe(join(windows, "dist", "Acme-Notes-1.2.3-windows-x64.zip"));
    const entries = readZip(new Uint8Array(readFileSync(artifact!.path)));
    expect(entries.map(entry => entry.path)).toEqual(["Acme-Notes-1.2.3/", "Acme-Notes-1.2.3/AcmeNotes.exe"]);
    expect(Buffer.from(entries[1]!.data).equals(Buffer.from(pe()))).toBe(true);
    expect(entries[1]!.mode & 0o777).toBe(0o755);
  });

  test("the .deb declares Depends from package.json and --depends, and refuses malformed relations", () => {
    const app = project("depends-app");
    const manifest = JSON.parse(readFileSync(join(app, "package.json"), "utf8"));
    manifest.tarve.linux = { depends: ["libasound2t64 | libasound2", "libc6 (>= 2.31)"] };
    writeFileSync(join(app, "package.json"), JSON.stringify(manifest));
    const exe = join(app, "dist", "AcmeNotes");
    writeFileSync(exe, elf());
    const control = (path: string) => decoder.decode(readTar(new Uint8Array(gunzipSync(readAr(new Uint8Array(readFileSync(path)))[1]!.data))).find(entry => entry.path === "./control")!.data);
    const [deb] = packageApp({ executable: exe, format: "deb", depends: ["libmpv2", "libc6 (>= 2.31)"], mtime: MTIME });
    expect(control(deb!.path)).toContain("Depends: libasound2t64 | libasound2, libc6 (>= 2.31), libmpv2\n");
    expect(control(packageApp({ executable: linuxExe, format: "deb", outDir: join(linux, "nodeps"), mtime: MTIME })[0]!.path)).not.toContain("Depends:");
    expect(() => packageApp({ executable: exe, format: "deb", depends: ["libc6 >= 2.31"] })).toThrow("Invalid Debian dependency");
    const accepted = ["libc6 (>= 1:2.31-0ubuntu9.9)", "libfoo:any", "libbar:amd64 (<< 2.0~rc1+dfsg-1)", "libbaz (=1.0)"];
    expect(control(packageApp({ executable: exe, format: "deb", depends: accepted, outDir: join(app, "accepted"), mtime: MTIME })[0]!.path))
      .toContain(`Depends: libasound2t64 | libasound2, libc6 (>= 2.31), ${accepted.join(", ")}\n`);
    // What dpkg would refuse, or what would break out of the Depends field.
    for (const refused of ["libc6\n(>= 2.31)", "libc6 (>= 2.31,evil)", "libc6 (>= <2)", "libc6 (>= 2.31)\nPre-Depends: evil", "libc6 (>= 2.31-)", "libc6 (> 2.31)", "libc6, libmpv2", "libc6 (>= a1)", "libc6 [amd64]", "Libc6"]) {
      expect(() => packageApp({ executable: exe, format: "deb", depends: [refused] })).toThrow("Invalid Debian dependency");
    }
  });

  test("defaults to deb + tar for Linux and zip for Windows", () => {
    expect(packageApp({ executable: linuxExe, outDir: join(linux, "defaults"), mtime: MTIME }).map(item => item.format)).toEqual(["deb", "tar"]);
    expect(packageApp({ executable: windowsExe, outDir: join(windows, "defaults"), mtime: MTIME }).map(item => item.format)).toEqual(["zip"]);
  });

  test("writes an MSIX layout with AppxManifest.xml when makeappx is unavailable", () => {
    const [artifact] = packageApp({ executable: windowsExe, format: "msix", makeappx: false, publisher: "Acme Inc." });
    expect(artifact!.packed).toBe(false);
    expect(artifact!.note).toContain("makeappx pack");
    const manifest = readFileSync(join(artifact!.path, "AppxManifest.xml"), "utf8");
    expect(manifest).toContain('<Identity Name="Acme.Notes" Publisher="CN=Acme Inc." Version="1.2.3.0" ProcessorArchitecture="x64" />');
    expect(manifest).toContain('Executable="AcmeNotes.exe" EntryPoint="Windows.FullTrustApplication"');
    expect(manifest).toContain('<rescap:Capability Name="runFullTrust" />');
    expect(manifest).not.toContain("DeviceCapability");
    for (const logo of ["StoreLogo", "Square44x44Logo", "Square150x150Logo"]) expect(existsSync(join(artifact!.path, "Assets", `${logo}.png`))).toBe(true);
    expect(readFileSync(join(artifact!.path, "AcmeNotes.exe")).equals(Buffer.from(pe()))).toBe(true);
  });

  test("the MSIX manifest declares the device capabilities the app's plugins need, each once", () => {
    const app = project("plugin-app");
    const exe = join(app, "dist", "AcmeNotes.exe");
    writeFileSync(exe, pe());
    const json = JSON.parse(readFileSync(join(app, "package.json"), "utf8"));
    writeFileSync(join(app, "package.json"), JSON.stringify({ ...json, dependencies: { recorder: "1", camera: "1" } }));
    const plugin = (name: string, windows: object) => {
      mkdirSync(join(app, "node_modules", name), { recursive: true });
      writeFileSync(join(app, "node_modules", name, "package.json"), JSON.stringify({ name, version: "1.0.0", tarve: { plugin: "./index.js", windows } }));
    };
    plugin("recorder", { deviceCapabilities: ["microphone"] });
    plugin("camera", { deviceCapabilities: ["webcam", "microphone"] });
    const [artifact] = packageApp({ executable: exe, entrypoint: join(app, "app.tsx"), format: "msix", makeappx: false });
    const manifest = readFileSync(join(artifact!.path, "AppxManifest.xml"), "utf8");
    const capabilities = manifest.slice(manifest.indexOf("<Capabilities>"), manifest.indexOf("</Capabilities>"));
    expect(capabilities).toBe([
      "<Capabilities>",
      '    <rescap:Capability Name="runFullTrust" />',
      '    <DeviceCapability Name="microphone" />',
      '    <DeviceCapability Name="webcam" />',
      "  ",
    ].join("\n"));
    plugin("camera", { deviceCapabilities: ["web cam"] });
    expect(() => packageApp({ executable: exe, entrypoint: join(app, "app.tsx"), format: "msix", makeappx: false })).toThrow("tarve.windows.deviceCapabilities");
  });

  test("ships a Go app's native runtime beside its executable, under the name it loads", () => {
    const go = project("go-app");
    const goLinux = join(go, "dist", "AcmeNotes");
    writeFileSync(goLinux, goBuild(elf()));
    const goWindows = join(go, "dist", "AcmeNotes.exe");
    writeFileSync(goWindows, goBuild(pe()));
    const so = join(go, "built-runtime.so");
    writeFileSync(so, "linux runtime");
    const dll = join(go, "built-runtime.dll");
    writeFileSync(dll, "windows runtime");

    const [deb, tar] = packageApp({ executable: goLinux, format: ["deb", "tar"], nativeLibrary: so, outDir: join(go, "linux"), mtime: MTIME });
    const data = readTar(new Uint8Array(gunzipSync(readAr(new Uint8Array(readFileSync(deb!.path)))[2]!.data)));
    expect(decoder.decode(data.find(entry => entry.path === "./opt/acme-notes/libtarve_native.so")!.data)).toBe("linux runtime");
    const archive = readTar(new Uint8Array(gunzipSync(readFileSync(tar!.path))));
    expect(decoder.decode(archive.find(entry => entry.path === "acme-notes-1.2.3/libtarve_native.so")!.data)).toBe("linux runtime");
    expect(decoder.decode(archive.find(entry => entry.path.endsWith("install.sh"))!.data)).toContain(`cp "$here/"'libtarve_native.so' "$app/"'libtarve_native.so'`);

    const [zip, msix] = packageApp({ executable: goWindows, format: ["zip", "msix"], makeappx: false, nativeLibrary: dll, outDir: join(go, "windows"), mtime: MTIME });
    const entries = readZip(new Uint8Array(readFileSync(zip!.path)));
    expect(entries.map(entry => entry.path)).toEqual(["Acme-Notes-1.2.3/", "Acme-Notes-1.2.3/AcmeNotes.exe", "Acme-Notes-1.2.3/tarve_native.dll"]);
    expect(decoder.decode(entries[2]!.data)).toBe("windows runtime");
    expect(readFileSync(join(msix!.path, "tarve_native.dll"), "utf8")).toBe("windows runtime");
  });

  test("rejects a format for the wrong OS and invalid values", () => {
    expect(() => packageApp({ executable: windowsExe, format: "deb" })).toThrow(/Linux executable/);
    expect(() => packageApp({ executable: linuxExe, format: "msix" })).toThrow(/Windows executable/);
    expect(() => parsePackageFormats("deb,appimage")).toThrow(/appimage/);
    expect(parsePackageFormats("deb, zip,deb")).toEqual(["deb", "zip"]);
    expect(parsePackageFormats("rpm")).toEqual(["rpm"]);
    expect(() => packageApp({ executable: windowsExe, format: "rpm" })).toThrow(/Linux executable/);
    expect(msixVersion("1.2.3-beta.1")).toBe("1.2.3.0");
    expect(() => msixVersion("1.70000")).toThrow();
    expect(debianPackageName("My Cool_App!")).toBe("my-cool-app");
    expect(debianPackageName("X")).toBe("x-app");
  });

  test("tar keeps paths over 100 bytes through the ustar prefix", () => {
    const long = `${"directory/".repeat(12)}file.txt`;
    const [entry] = readTar(createTar([{ path: long, data: new TextEncoder().encode("hi") }], MTIME));
    expect(entry!.path).toBe(long);
    expect(decoder.decode(entry!.data)).toBe("hi");
  });

  // libarchive (bsdtar, bundled with Windows 10+ and most Linux distributions) reads ar, tar and zip.
  const bsdtar = spawnSync("tar", ["--version"], { encoding: "utf8" });
  test.skipIf(bsdtar.status !== 0 || !/bsdtar|libarchive/.test(bsdtar.stdout ?? ""))("bsdtar lists the produced archives", () => {
    const deb = join(linux, "dist", "acme-notes_1.2.3_amd64.deb");
    const list = (file: string) => spawnSync("tar", ["-tf", file], { encoding: "utf8" }).stdout.split(/\r?\n/).filter(Boolean);
    expect(list(deb)).toEqual(["debian-binary", "control.tar.gz", "data.tar.gz"]);
    expect(list(join(linux, "out", "acme-notes-1.2.3-linux-x64.tar.gz"))).toContain("acme-notes-1.2.3/install.sh");
    expect(list(join(windows, "dist", "Acme-Notes-1.2.3-windows-x64.zip"))).toContain("Acme-Notes-1.2.3/AcmeNotes.exe");
    // libarchive reads an RPM's payload.
    const [rpm] = packageApp({ executable: linuxExe, format: "rpm", outDir: join(linux, "bsdtar"), mtime: MTIME });
    expect(list(rpm!.path)).toContain("./usr/lib/acme-notes/AcmeNotes");
  });
});
