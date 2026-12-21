import { afterAll, describe, expect, test } from "bun:test";
import { spawn, spawnSync } from "node:child_process";
import { createHash, createHmac, generateKeyPairSync, randomBytes, randomUUID, sign } from "node:crypto";
import { closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { gunzipSync } from "node:zlib";
import { readZip } from "./archive-readers";
import type { BuildOptions } from "./build";
import { findMakeAppx, packageApp } from "./package-installer";
import { packageSetup } from "./setup-build";
import { findSignTool, moveOver, runSigner, signWindowsFile, signedWindowsBytes, windowsSignConfig, type SignRun, type SignRunner } from "./windows-sign";

const root = mkdtempSync(join(tmpdir(), "tarve-sign-"));
afterAll(() => rmSync(root, { recursive: true, force: true }));
const PASSWORD = "tarve-test-only-password";

// ---- a self-signed code signing certificate, made here (never a real key) ----------------------

const concat = (parts: readonly Uint8Array[]) => new Uint8Array(Buffer.concat(parts));
function der(tag: number, ...parts: Uint8Array[]): Uint8Array {
  const body = concat(parts);
  const size = body.length < 0x80 ? [body.length] : (() => {
    const bytes: number[] = [];
    for (let n = body.length; n > 0; n = Math.floor(n / 256)) bytes.unshift(n % 256);
    return [0x80 | bytes.length, ...bytes];
  })();
  return concat([Uint8Array.of(tag, ...size), body]);
}
const seq = (...parts: Uint8Array[]) => der(0x30, ...parts);
const set = (...parts: Uint8Array[]) => der(0x31, ...parts);
const octets = (bytes: Uint8Array) => der(0x04, bytes);
const explicit = (index: number, ...parts: Uint8Array[]) => der(0xa0 + index, ...parts);
const integer = (value: number | Uint8Array) => der(0x02, typeof value === "number" ? Uint8Array.of(value) : value);
const NULL = Uint8Array.of(0x05, 0x00);
function oid(dotted: string): Uint8Array {
  const [first, second, ...rest] = dotted.split(".").map(Number);
  const bytes = [first! * 40 + second!];
  for (const arc of rest) {
    const chunk = [arc & 0x7f];
    for (let n = Math.floor(arc / 128); n > 0; n = Math.floor(n / 128)) chunk.unshift(0x80 | (n & 0x7f));
    bytes.push(...chunk);
  }
  return der(0x06, Uint8Array.from(bytes));
}
const utcTime = (date: Date) => der(0x17, new TextEncoder().encode(date.toISOString().replace(/[-:T]/g, "").slice(2, 14) + "Z"));

/** PKCS#12 key derivation (RFC 7292 appendix B) with SHA-256, for the MAC key. */
function pkcs12Key(password: string, salt: Uint8Array, iterations: number, id: number, size: number): Uint8Array {
  const v = 64;
  const fill = (data: Uint8Array) => Uint8Array.from({ length: v * Math.ceil(data.length / v) }, (_, index) => data[index % data.length]!);
  const pass = Buffer.from(`${password}\0`, "utf16le").swap16();
  const input = concat([fill(salt), fill(pass)]);
  const out: Uint8Array[] = [];
  for (let produced = 0; produced < size; produced += 32) {
    let digest = createHash("sha256").update(new Uint8Array(v).fill(id)).update(input).digest();
    for (let round = 1; round < iterations; round++) digest = createHash("sha256").update(digest).digest();
    out.push(digest);
    const block = fill(digest);
    for (let offset = 0; offset < input.length; offset += v) {
      let carry = 1;
      for (let index = v - 1; index >= 0; index--) {
        const sum = input[offset + index]! + block[index]! + carry;
        input[offset + index] = sum & 0xff;
        carry = sum >> 8;
      }
    }
  }
  return concat(out).subarray(0, size);
}

/** A self-signed RSA code signing certificate as a password-protected .pfx, and its DER. */
function testCertificate(password: string): { pfx: Uint8Array; certificate: Uint8Array } {
  const { publicKey, privateKey } = generateKeyPairSync("rsa", { modulusLength: 2048 });
  const name = seq(set(seq(oid("2.5.4.3"), der(0x0c, new TextEncoder().encode("Tarve Test Signing")))));
  const algorithm = seq(oid("1.2.840.113549.1.1.11"), NULL);
  const now = Date.now();
  const serial = randomBytes(8);
  serial[0] = serial[0]! & 0x7f;
  const tbs = seq(
    explicit(0, integer(2)), integer(serial), algorithm, name,
    seq(utcTime(new Date(now - 86_400_000)), utcTime(new Date(now + 30 * 86_400_000))), name,
    new Uint8Array(publicKey.export({ type: "spki", format: "der" })),
    explicit(3, seq(
      seq(oid("2.5.29.15"), Uint8Array.of(0x01, 0x01, 0xff), octets(Uint8Array.of(0x03, 0x02, 0x07, 0x80))),
      seq(oid("2.5.29.37"), octets(seq(oid("1.3.6.1.5.5.7.3.3")))),
    )),
  );
  const certificate = seq(tbs, algorithm, der(0x03, Uint8Array.of(0), new Uint8Array(sign("sha256", tbs, privateKey))));
  const keyId = set(seq(oid("1.2.840.113549.1.9.21"), set(octets(Uint8Array.of(1, 2, 3, 4)))));
  const data = (bytes: Uint8Array) => seq(oid("1.2.840.113549.1.7.1"), explicit(0, octets(bytes)));
  const certBag = seq(oid("1.2.840.113549.1.12.10.1.3"), explicit(0, seq(oid("1.2.840.113549.1.9.22.1"), explicit(0, octets(certificate)))), keyId);
  const encryptedKey = new Uint8Array(privateKey.export({ type: "pkcs8", format: "der", cipher: "aes-256-cbc", passphrase: password }));
  const keyBag = seq(oid("1.2.840.113549.1.12.10.1.2"), explicit(0, encryptedKey), keyId);
  const authSafe = seq(data(seq(certBag)), data(seq(keyBag)));
  const salt = randomBytes(16);
  const mac = createHmac("sha256", pkcs12Key(password, salt, 2048, 3, 32)).update(authSafe).digest();
  const pfx = seq(integer(3), data(authSafe), seq(seq(seq(oid("2.16.840.1.101.3.4.2.1"), NULL), octets(mac)), octets(salt), der(0x02, Uint8Array.of(0x08, 0x00))));
  return { pfx, certificate };
}

/** The smallest valid PE32+ GUI executable signtool and osslsigncode accept: one .text section holding `ret`. */
function minimalPe(): Uint8Array {
  const bytes = new Uint8Array(0x400);
  const view = new DataView(bytes.buffer);
  bytes.set([0x4d, 0x5a]);
  view.setUint32(0x3c, 0x40, true);
  bytes.set([0x50, 0x45, 0, 0], 0x40);
  view.setUint16(0x44, 0x8664, true);
  view.setUint16(0x46, 1, true);
  view.setUint16(0x54, 0xf0, true);
  view.setUint16(0x56, 0x22, true);
  const optional = 0x58;
  view.setUint16(optional, 0x20b, true);
  view.setUint32(optional + 4, 0x200, true);
  view.setUint32(optional + 16, 0x1000, true);
  view.setUint32(optional + 20, 0x1000, true);
  view.setBigUint64(optional + 24, 0x140000000n, true);
  view.setUint32(optional + 32, 0x1000, true);
  view.setUint32(optional + 36, 0x200, true);
  view.setUint16(optional + 40, 6, true);
  view.setUint16(optional + 48, 6, true);
  view.setUint32(optional + 56, 0x2000, true);
  view.setUint32(optional + 60, 0x200, true);
  view.setUint16(optional + 68, 2, true);
  view.setUint16(optional + 70, 0x8160, true);
  view.setBigUint64(optional + 72, 0x100000n, true);
  view.setBigUint64(optional + 80, 0x1000n, true);
  view.setBigUint64(optional + 88, 0x100000n, true);
  view.setBigUint64(optional + 96, 0x1000n, true);
  view.setUint32(optional + 108, 16, true);
  const section = optional + 0xf0;
  bytes.set(new TextEncoder().encode(".text"), section);
  view.setUint32(section + 8, 1, true);
  view.setUint32(section + 12, 0x1000, true);
  view.setUint32(section + 16, 0x200, true);
  view.setUint32(section + 20, 0x200, true);
  view.setUint32(section + 36, 0x60000020, true);
  bytes[0x200] = 0xc3;
  return bytes;
}

/** The DER of the certificate table a signed PE carries (empty when unsigned). */
function certificateTable(pe: Uint8Array): Uint8Array {
  const view = new DataView(pe.buffer, pe.byteOffset, pe.byteLength);
  const directory = view.getUint32(0x3c, true) + 0x18 + 0x70 + 4 * 8;
  const offset = view.getUint32(directory, true), size = view.getUint32(directory + 4, true);
  return pe.subarray(offset, offset + size);
}

const contains = (haystack: Uint8Array, needle: Uint8Array) => Buffer.from(haystack).includes(Buffer.from(needle));

/** The user's private key files (CAPI and CNG); none elsewhere, where signing keeps no keys. */
let roaming: string | undefined;
function keyContainers(): string[] {
  if (process.platform !== "win32") return [];
  // The key storage writes to the profile's roaming folder whatever APPDATA says (a test runner may point it elsewhere).
  roaming ??= /AppData\s+REG_\w+\s+(.+)/.exec(spawnSync("reg", ["query", "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Shell Folders", "/v", "AppData"], { encoding: "utf8", windowsHide: true }).stdout)![1]!.trim();
  const crypto = join(roaming, "Microsoft", "Crypto");
  // Files only: CAPI keeps a user's keys in a folder named by the user's SID (RSA\<SID>), which stays once made, empty or not.
  return ["RSA", "Keys"].flatMap(folder => existsSync(join(crypto, folder))
    ? readdirSync(join(crypto, folder), { recursive: true }).map(String).filter(name => statSync(join(crypto, folder, name), { throwIfNoEntry: false })?.isFile())
    : []).sort();
}

function project(name: string, sign?: object): string {
  const directory = join(root, name);
  mkdirSync(join(directory, "dist"), { recursive: true });
  writeFileSync(join(directory, "package.json"), JSON.stringify({ name, version: "1.0.0", tarve: { name: "Signed App", ...(sign ? { windows: { sign } } : {}) } }));
  writeFileSync(join(directory, "dist", "Signed.exe"), minimalPe());
  return directory;
}

// ---- tests ----------------------------------------------------------------------------------------

describe("Windows signing", () => {
  test("reads tarve.windows.sign, resolves paths and refuses a password in the configuration", () => {
    const directory = project("config", { certificate: "certs/app.pfx", passwordEnv: "APP_PFX_PASSWORD", timestampUrl: "http://timestamp.test" });
    expect(windowsSignConfig(join(directory, "dist", "Signed.exe"))).toEqual({
      certificate: join(directory, "certs", "app.pfx"), passwordEnv: "APP_PFX_PASSWORD", timestampUrl: "http://timestamp.test",
    });
    expect(windowsSignConfig(join(directory, "dist", "Signed.exe"), { passwordEnv: "OTHER" })?.passwordEnv).toBe("OTHER");
    expect(windowsSignConfig(join(project("unsigned"), "dist", "Signed.exe"))).toBeUndefined();
    expect(() => windowsSignConfig(join(project("leaky", { certificate: "a.pfx", password: "hunter2" }), "dist", "Signed.exe"))).toThrow("environment variable");
    expect(() => windowsSignConfig(join(project("literal", { certificate: "a.pfx", passwordEnv: "hunter 2!" }), "dist", "Signed.exe"))).toThrow("name of an environment variable");
  });

  test("the password from the named variable reaches the signer on stdin, never on a command line", () => {
    const file = join(root, "fake.exe");
    writeFileSync(file, minimalPe());
    const certificate = join(root, "fake.pfx");
    writeFileSync(certificate, "not used by the fake tool");
    const signtool = join(root, "signtool.exe"), osslsigncode = join(root, "osslsigncode");
    writeFileSync(signtool, "");
    writeFileSync(osslsigncode, "");
    const calls: { command: string; args: readonly string[]; run: SignRun }[] = [];
    const fake: SignRunner = (command, args, run) => {
      calls.push({ command, args, run });
      const out = args.includes("-out") ? args[args.indexOf("-out") + 1]! : file;
      writeFileSync(out, Buffer.concat([readFileSync(file), Buffer.from("signature")]));
    };
    const env = { TARVE_TEST_PFX: PASSWORD };
    signWindowsFile(file, { certificate, passwordEnv: "TARVE_TEST_PFX", tool: signtool }, fake, env);
    signWindowsFile(file, { certificate, passwordEnv: "TARVE_TEST_PFX", tool: osslsigncode }, fake, env);
    // signtool takes a password only as /p: Windows PowerShell opens the .pfx with it from stdin and
    // signtool signs with the key container that made.
    const [powershell, ossl] = calls;
    expect(basename(powershell!.command)).toBe("powershell.exe");
    const script = Buffer.from(powershell!.args.at(-1)!, "base64").toString("utf16le");
    expect(script).toContain(`& '${signtool}' sign /fd sha256 /f $cer /csp $provider /kc $container '${file}'`);
    expect(Buffer.from(powershell!.run.input!, "base64").toString("utf8")).toBe(PASSWORD);
    expect(powershell!.run.label).toBe("signtool.exe");
    expect(ossl!.args).toEqual(["sign", "-pkcs12", certificate, "-readpass", process.platform === "win32" ? "-" : "/dev/stdin", "-h", "sha256", "-in", file, "-out", `${file}.signed`]);
    expect(ossl!.run.input).toBe(PASSWORD);
    for (const call of calls) {
      for (const text of [call.command, ...call.args, script]) expect(text).not.toContain(PASSWORD);
      expect(call.run.secrets).toContain(PASSWORD);
    }
  });

  test("a missing password variable or tool is an error that does not echo passwordEnv", () => {
    const file = join(root, "plain.exe");
    writeFileSync(file, minimalPe());
    const certificate = join(root, "plain.pfx");
    writeFileSync(certificate, "x");
    const signtool = join(root, "signtool.exe");
    writeFileSync(signtool, "");
    let message = "";
    try { signWindowsFile(file, { certificate, passwordEnv: "Hunter2Password", tool: signtool }, () => {}, {}); } catch (error) { message = (error as Error).message; }
    expect(message).toContain("passwordEnv");
    expect(message).not.toContain("Hunter2Password");
    expect(() => signWindowsFile(file, { certificate, tool: join(root, "nowhere", "signtool.exe") }, () => {}, {}))
      .toThrow(`The signing tool ${join(root, "nowhere", "signtool.exe")} was not found`);
    expect(() => signWindowsFile(file, { certificate }, () => {}, { TARVE_SIGNTOOL: join(root, "nowhere", "osslsigncode") })).toThrow("was not found");
    expect(findSignTool(join(root, "nowhere", "signtool.exe"))).toBeUndefined();
    expect(findSignTool(signtool)).toBe(signtool);
    expect(() => signWindowsFile(file, { certificate, tool: signtool }, () => {}, {})).toThrow("unchanged");
  });

  test("a failing tool's output reaches the error with the password masked", () => {
    // A stand-in tool that echoes what it read, as a tool reporting its input would.
    let message = "";
    try {
      runSigner(process.execPath, ["-e", "process.stdin.on('data', data => console.log('read ' + data)); process.stdin.on('end', () => process.exit(2))"], { secrets: [PASSWORD], input: PASSWORD, label: "signtool.exe" });
    } catch (error) {
      message = (error as Error).message;
    }
    expect(message).toContain("signtool.exe failed (exit 2)");
    expect(message).toContain("read ***");
    expect(message).not.toContain(PASSWORD);
  });

  test("refuses txiki.js executables, whose trailer must end the file", () => {
    const file = join(root, "txiki.exe");
    writeFileSync(file, Buffer.concat([Buffer.from(minimalPe()), Buffer.from("tx1k1.js"), Buffer.alloc(4)]));
    const certificate = join(root, "unused.pfx");
    writeFileSync(certificate, "");
    expect(() => signWindowsFile(file, { certificate, tool: "signtool.exe" }, () => { throw new Error("must not run"); })).toThrow("txiki.js");
  });

  const tool = findSignTool();
  test.skipIf(!tool)(`tarve package signs the executable with the configured certificate (${tool ?? "skipped: no signtool (Windows SDK) or osslsigncode on PATH"})`, () => {
    const { pfx, certificate } = testCertificate(PASSWORD);
    const directory = project("real", { certificate: "test.pfx", passwordEnv: "TARVE_TEST_PFX_PASSWORD" });
    writeFileSync(join(directory, "test.pfx"), pfx);
    const executable = join(directory, "dist", "Signed.exe");
    process.env.TARVE_TEST_PFX_PASSWORD = PASSWORD;
    try {
      const [zip] = packageApp({ executable, format: "zip", outDir: join(directory, "out"), mtime: 1_700_000_000 });
      const packed = readZip(new Uint8Array(readFileSync(zip!.path))).find(entry => entry.path.endsWith("/Signed.exe"))!;
      const table = certificateTable(packed.data);
      expect(table.length).toBeGreaterThan(0);
      expect(contains(table, certificate)).toBe(true);
      // The built executable is left as it was.
      expect(certificateTable(new Uint8Array(readFileSync(executable))).length).toBe(0);
    } finally {
      delete process.env.TARVE_TEST_PFX_PASSWORD;
    }
  });

  /** An osslsigncode stand-in: logs the file it signs and appends SIGNED(<name>), or refuses files `fail` matches. */
  const fakeSigner = (log: string[], fail?: RegExp): SignRunner => (_command, args) => {
    const input = args[args.indexOf("-in") + 1]!, out = args[args.indexOf("-out") + 1]!;
    log.push(basename(input));
    if (fail?.test(basename(input))) throw new Error(`osslsigncode failed (exit 1): timestamp server unreachable for ${basename(input)}`);
    writeFileSync(out, Buffer.concat([readFileSync(input), Buffer.from(`SIGNED(${basename(input)})`)]));
  };
  const fakeSigning = (directory: string) => {
    writeFileSync(join(directory, "cert.pfx"), "x");
    writeFileSync(join(directory, "osslsigncode"), "");
    return { certificate: join(directory, "cert.pfx"), tool: join(directory, "osslsigncode") };
  };
  const endsWith = (path: string, text: string) => readFileSync(path).toString("latin1").endsWith(text);
  /**
   * Opens `path` (made empty if missing) from another process without letting it be deleted, as some
   * scanners do, and returns once it is held; synchronous, for sign runners. The result lets it go.
   */
  const holdWithoutDelete = (path: string): (() => Promise<void>) => {
    const marker = join(root, `held-${randomUUID()}`);
    const holder = spawn("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", `$h = [IO.File]::Open('${path}', 'OpenOrCreate', 'Read', 'Read'); [IO.File]::WriteAllText('${marker}', ''); [void][Console]::In.ReadToEnd(); $h.Close()`], { stdio: ["pipe", "ignore", "ignore"], windowsHide: true });
    const exited = new Promise(resolve => holder.once("exit", resolve));
    const until = Date.now() + 30_000;
    while (!existsSync(marker)) {
      if (Date.now() > until) { holder.kill(); throw new Error(`could not hold ${path}`); }
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 20);
    }
    return async () => { holder.stdin.end(); await exited; };
  };

  test("the signed file replaces the unsigned one while another process has it open, as a scanner or indexer may", () => {
    const directory = project("held");
    const file = join(directory, "dist", "Signed.exe");
    // Node and Bun open files letting them be deleted, as scanners and indexers do; Windows still refuses a rename over them.
    const held = openSync(file, "r");
    try {
      signWindowsFile(file, fakeSigning(directory), fakeSigner([]));
    } finally {
      closeSync(held);
    }
    expect(endsWith(file, "SIGNED(Signed.exe)")).toBe(true);
    expect(readdirSync(join(directory, "dist"))).toEqual(["Signed.exe"]);
  });

  test.skipIf(process.platform !== "win32")("a file another process holds without letting it be deleted moves once it lets go", async () => {
    const source = join(root, "moved.new"), destination = join(root, "moved.exe");
    writeFileSync(source, "new");
    writeFileSync(destination, "old");
    const holder = spawn("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", `$h = [IO.File]::Open('${source}', 'Open', 'Read', 'Read'); 'held'; Start-Sleep -Milliseconds 500; $h.Close()`], { stdio: ["ignore", "pipe", "ignore"], windowsHide: true });
    const exited = new Promise(resolve => holder.once("exit", resolve));
    await new Promise(resolve => holder.stdout.once("data", resolve));
    moveOver(source, destination);
    await exited;
    expect(readFileSync(destination, "utf8")).toBe("new");
    expect(existsSync(source)).toBe(false);
  });

  const node = Bun.which("node");
  test.skipIf(process.platform !== "win32" || !node)(`a destination held until the end fails the move 5 s after the first try, under Node too, where each try takes longer (${node ?? "skipped: Node.js is not on PATH"})`, async () => {
    const entry = join(root, "move-over.ts");
    writeFileSync(entry, `import { moveOver } from ${JSON.stringify(join(import.meta.dir, "windows-sign.ts"))};
const start = performance.now();
try { moveOver(process.argv[2], process.argv[3]); console.log("moved"); } catch (error) { console.log(error.code, Math.round(performance.now() - start)); }
`);
    const built = await Bun.build({ entrypoints: [entry], outdir: join(root, "move-over"), target: "node", naming: "[name].mjs" });
    expect(built.success).toBe(true);
    const source = join(root, "bounded.new"), destination = join(root, "bounded.exe");
    writeFileSync(source, "new");
    const release = holdWithoutDelete(destination);
    try {
      const [code, elapsed] = spawnSync(node!, [built.outputs[0]!.path, source, destination], { encoding: "utf8", windowsHide: true }).stdout.trim().split(" ");
      expect(code).toMatch(/^(EBUSY|EPERM)$/);
      expect(Number(elapsed)).toBeGreaterThanOrEqual(5_000);
      expect(Number(elapsed)).toBeLessThan(6_000);
    } finally {
      await release();
    }
    expect(readFileSync(source, "utf8")).toBe("new");
  }, 30_000);

  test.skipIf(process.platform !== "win32")("setup: an installer that cannot be moved in leaves no .partial, and the error is the move's", async () => {
    const directory = project("setup-held");
    const executable = join(directory, "dist", "Signed.exe");
    const outDir = join(directory, "out");
    const name = "Signed-App-Setup-1.0.0-win32-x64.exe";
    const signer = fakeSigner([]);
    let release: (() => Promise<void>) | undefined;
    // The previous installer, which a scanner opened without letting it be deleted, until after the move gives up.
    const holding: SignRunner = (command, args, run) => {
      signer(command, args, run);
      if (basename(args[args.indexOf("-in") + 1]!) === name) release = holdWithoutDelete(join(outDir, name));
    };
    const buildApp = async (options: BuildOptions) => {
      writeFileSync(options.outfile!, minimalPe());
      return options.outfile!;
    };
    try {
      await expect(packageSetup({ executable, outDir, sign: fakeSigning(directory), signRunner: holding, buildApp })).rejects.toThrow(/^(EBUSY|EPERM)\b/);
      expect(readdirSync(outDir)).toEqual([name]);
    } finally {
      await release?.();
    }
  }, 30_000);

  test("setup: the app is signed before it is embedded and the installer last; a failed signing leaves no installer", async () => {
    const directory = project("setup-order");
    const executable = join(directory, "dist", "Signed.exe");
    const sign = fakeSigning(directory);
    const builds: BuildOptions[] = [];
    const buildApp = async (options: BuildOptions) => {
      builds.push(options);
      writeFileSync(options.outfile!, minimalPe());
      return options.outfile!;
    };
    const outDir = join(directory, "out");
    const log: string[] = [];
    const artifact = await packageSetup({ executable, outDir, sign, signRunner: fakeSigner(log), buildApp });
    const name = basename(artifact.path);
    expect(artifact.path).toBe(join(outDir, "Signed-App-Setup-1.0.0-win32-x64.exe"));
    expect(log).toEqual(["Signed.exe", name]);
    expect(endsWith(artifact.path, `SIGNED(${name})`)).toBe(true);
    // The overlay (before the installer's signature) carries the app as it was signed.
    const installer = readFileSync(artifact.path);
    const footer = installer.lastIndexOf("TARVEOVL") - 8;
    const overlay = installer.subarray(footer - installer.readUInt32LE(footer), footer);
    expect(Buffer.from(gunzipSync(overlay)).toString("latin1").endsWith("SIGNED(Signed.exe)")).toBe(true);
    expect(artifact.note).toContain("the Uninstall.exe it installs is not");

    // The installer's signing fails after the build: nothing is left under its name, not even the
    // installer the run before wrote there.
    const failed: string[] = [];
    await expect(packageSetup({ executable, outDir, sign, signRunner: fakeSigner(failed, /Setup/), buildApp })).rejects.toThrow("timestamp server unreachable");
    expect(failed).toEqual(["Signed.exe", name]);
    expect(readdirSync(outDir)).toEqual([]);

    // A txiki.js installer cannot be signed: refused before anything is built.
    const before = builds.length;
    await expect(packageSetup({ executable, outDir, sign, signRunner: fakeSigner([]), buildApp, runtime: "txiki" })).rejects.toThrow("txiki.js installer cannot carry");
    expect(builds.length).toBe(before);
    expect(readdirSync(outDir)).toEqual([]);
  });

  const makeappx = findMakeAppx();
  test.skipIf(!makeappx)(`msix: the executable is signed before it is packed and the .msix after; a failed signing leaves no .msix (${makeappx ?? "skipped: makeappx (Windows SDK) not found"})`, () => {
    const directory = project("msix-order");
    const executable = join(directory, "dist", "Signed.exe");
    const sign = fakeSigning(directory);
    const outDir = join(directory, "out");
    const log: string[] = [];
    const [msix] = packageApp({ executable, format: "msix", outDir, sign, signRunner: fakeSigner(log), publisher: "CN=Tarve Test" });
    expect(msix!.packed).toBe(true);
    expect(log[0]).toBe("Signed.exe");
    expect(log[1]).toMatch(/\.msix$/);
    expect(log).toHaveLength(2);
    expect(endsWith(join(outDir, "Signed-App-1.0.0-msix", "Signed.exe"), "SIGNED(Signed.exe)")).toBe(true);
    expect(endsWith(msix!.path, `SIGNED(${log[1]})`)).toBe(true);

    expect(() => packageApp({ executable, format: "msix", outDir, sign, signRunner: fakeSigner([], /\.msix$/), publisher: "CN=Tarve Test" })).toThrow("timestamp server unreachable");
    expect(readdirSync(outDir).filter(file => file.endsWith(".msix"))).toEqual([]);
  });

  test.skipIf(!makeappx)(`msix: a signed .msix a scanner still holds when the move gives up: the error is the move's and names the file left (${makeappx ?? "skipped: makeappx (Windows SDK) not found"})`, async () => {
    const directory = project("msix-held");
    const executable = join(directory, "dist", "Signed.exe");
    writeFileSync(join(directory, "cert.pfx"), "x");
    writeFileSync(join(directory, "signtool.exe"), "");
    const outDir = join(directory, "out");
    const unsigned = join(outDir, "Signed-App-1.0.0-x64.unsigned.msix");
    let release: (() => Promise<void>) | undefined;
    // A signtool stand-in signing in place; the .msix it signed is opened without letting it be deleted.
    const holding: SignRunner = (_command, args) => {
      const file = args.at(-1)!;
      writeFileSync(file, Buffer.concat([readFileSync(file), Buffer.from("SIGNED")]));
      if (file.endsWith(".msix")) release = holdWithoutDelete(file);
    };
    let message = "";
    try {
      packageApp({ executable, format: "msix", outDir, sign: { certificate: join(directory, "cert.pfx"), tool: join(directory, "signtool.exe") }, signRunner: holding, publisher: "CN=Tarve Test" });
    } catch (error) {
      message = (error as Error).message;
    } finally {
      await release?.();
    }
    expect(message).toStartWith(`EBUSY: resource busy or locked, rename '${unsigned}'`);
    expect(message).toContain(`(${unsigned} is left behind: `);
    expect(readdirSync(outDir).filter(file => file.endsWith(".msix"))).toEqual([basename(unsigned)]);
  }, 30_000);

  test.skipIf(!makeappx)(`msix: makeappx failing over a leftover .msix a scanner holds: the error is makeappx's and names the file left (${makeappx ?? "skipped: makeappx (Windows SDK) not found"})`, async () => {
    const directory = project("msix-leftover");
    const executable = join(directory, "dist", "Signed.exe");
    writeFileSync(join(directory, "cert.pfx"), "x");
    writeFileSync(join(directory, "signtool.exe"), "");
    const outDir = join(directory, "out");
    mkdirSync(outDir, { recursive: true });
    const unsigned = join(outDir, "Signed-App-1.0.0-x64.unsigned.msix");
    // What a run before left, which a scanner opened without letting it be written or deleted.
    const release = holdWithoutDelete(unsigned);
    const signer: SignRunner = (_command, args) => writeFileSync(args.at(-1)!, Buffer.concat([readFileSync(args.at(-1)!), Buffer.from("SIGNED")]));
    let message = "";
    try {
      packageApp({ executable, format: "msix", outDir, sign: { certificate: join(directory, "cert.pfx"), tool: join(directory, "signtool.exe") }, signRunner: signer, publisher: "CN=Tarve Test" });
    } catch (error) {
      message = (error as Error).message;
    } finally {
      await release();
    }
    expect(message).toStartWith(`makeappx failed (${makeappx})`);
    expect(message).toContain(`(${unsigned} is left behind: `);
  }, 60_000);

  /** A signtool stand-in signing in place, after which a scanner opens the file it signed without letting it be deleted; `fail`, it then fails. */
  const signedThenHeld = (held: string[], releases: (() => Promise<void>)[], fail = false): SignRunner => (_command, args) => {
    const file = args.at(-1)!;
    writeFileSync(file, Buffer.concat([readFileSync(file), Buffer.from("SIGNED")]));
    held.push(file);
    releases.push(holdWithoutDelete(file));
    if (fail) throw new Error("signtool failed (exit 1): timestamp server unreachable");
  };

  test.skipIf(process.platform !== "win32")("a signed copy a scanner still holds: the signed bytes come back and stderr names the folder left; a failed signing keeps its error, which names it", async () => {
    const directory = project("bytes-held");
    writeFileSync(join(directory, "cert.pfx"), "x");
    writeFileSync(join(directory, "signtool.exe"), "");
    const sign = { certificate: join(directory, "cert.pfx"), tool: join(directory, "signtool.exe") };
    const held: string[] = [], releases: (() => Promise<void>)[] = [];
    const warn = console.warn, said: string[] = [];
    console.warn = (message: string) => said.push(message);
    let signed: Uint8Array | undefined, message = "";
    try {
      signed = signedWindowsBytes(minimalPe(), "App.exe", sign, signedThenHeld(held, releases));
      signedWindowsBytes(minimalPe(), "App.exe", sign, signedThenHeld(held, releases, true));
    } catch (error) {
      message = (error as Error).message;
    } finally {
      console.warn = warn;
      for (const release of releases) await release();
      for (const file of held) rmSync(dirname(file), { recursive: true, force: true });
    }
    expect(Buffer.from(signed!).toString("latin1").endsWith("SIGNED")).toBe(true);
    expect(said).toEqual([expect.stringContaining(`Tarve: ${dirname(held[0]!)} is left behind: `)]);
    expect(message).toStartWith("signtool failed (exit 1): timestamp server unreachable");
    expect(message).toContain(`(${dirname(held[1]!)} is left behind: `);
  }, 30_000);

  test.skipIf(process.platform !== "win32")("setup: a staging file a scanner still holds neither fails the build nor replaces a failure's error, and is named as left", async () => {
    const directory = project("setup-staging-held");
    const executable = join(directory, "dist", "Signed.exe");
    const outDir = join(directory, "out");
    const stagings: string[] = [], releases: (() => Promise<void>)[] = [];
    // A build that leaves a file in the staging folder, which a scanner opened without letting it be deleted.
    const buildApp = (fail: boolean) => async (options: BuildOptions) => {
      writeFileSync(options.outfile!, minimalPe());
      stagings.push(dirname(options.outfile!));
      releases.push(holdWithoutDelete(join(dirname(options.outfile!), "scanned.tmp")));
      if (fail) throw new Error("bun build failed");
      return options.outfile!;
    };
    const warn = console.warn, said: string[] = [];
    console.warn = (message: string) => said.push(message);
    let built = false, message = "";
    try {
      built = existsSync((await packageSetup({ executable, outDir, buildApp: buildApp(false) })).path);
      await packageSetup({ executable, outDir, buildApp: buildApp(true) });
    } catch (error) {
      message = (error as Error).message;
    } finally {
      console.warn = warn;
      for (const release of releases) await release();
      for (const staging of stagings) rmSync(staging, { recursive: true, force: true });
    }
    expect(built).toBe(true);
    expect(said).toEqual([expect.stringContaining(`Tarve: ${stagings[0]} is left behind: `)]);
    expect(message).toStartWith("bun build failed");
    expect(message).toContain(`(${stagings[1]} is left behind: `);
  }, 30_000);

  test.skipIf(!tool)(`the real signer gets the password on no command line and leaves no key behind (${tool ?? "skipped: no signtool (Windows SDK) or osslsigncode on PATH"})`, () => {
    const { pfx, certificate } = testCertificate(PASSWORD);
    const pfxPath = join(root, "direct.pfx"), file = join(root, "direct.exe");
    writeFileSync(pfxPath, pfx);
    writeFileSync(file, minimalPe());
    const started: string[] = [];
    const recording: SignRunner = (command, args, run) => {
      started.push(command, ...args);
      if (command.endsWith("powershell.exe")) started.push(Buffer.from(args.at(-1)!, "base64").toString("utf16le"));
      runSigner(command, args, run);
    };
    const keys = keyContainers();
    signWindowsFile(file, { certificate: pfxPath, passwordEnv: "TARVE_TEST_PFX" }, recording, { ...process.env, TARVE_TEST_PFX: PASSWORD });
    expect(contains(certificateTable(new Uint8Array(readFileSync(file))), certificate)).toBe(true);
    for (const text of started) expect(text).not.toContain(PASSWORD);
    expect(keyContainers()).toEqual(keys);
    expect(readdirSync(tmpdir()).filter(name => name.startsWith("tarve-sign-") && name.endsWith(".cer"))).toEqual([]);
  });

  // signtool's own route: Windows PowerShell opens the .pfx.
  const signtool = tool && /signtool/i.test(basename(tool)) ? tool : undefined;
  const skipped = "skipped: signtool (Windows SDK) not found";
  const powershell = (script: string) => spawnSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", script], { encoding: "utf8", windowsHide: true });
  const signFixture = (name: string, password: string) => {
    const { pfx, certificate } = testCertificate(password);
    const pfxPath = join(root, `${name}.pfx`), file = join(root, `${name}.exe`);
    writeFileSync(pfxPath, pfx);
    writeFileSync(file, minimalPe());
    return { certificate, file, options: { certificate: pfxPath, passwordEnv: "TARVE_TEST_PFX" }, env: { ...process.env, TARVE_TEST_PFX: password } };
  };

  test.skipIf(!signtool)(`with PowerShell module logging on, the password reaches no event log (${signtool ?? skipped})`, async () => {
    const password = `tarve-test-${randomUUID()}`;
    const { file, options, env } = signFixture("logged", password);
    const probe = `tarve-probe-${randomUUID()}`;
    const since = new Date(Date.now() - 1000).toISOString();
    // What module logging by group policy records (events 4103 and 800), turned on for this run alone.
    const logged: SignRunner = (command, args, run) => {
      const script = Buffer.from(args.at(-1)!, "base64").toString("utf16le");
      const enable = `Import-Module Microsoft.PowerShell.Utility, Microsoft.PowerShell.Management, Microsoft.PowerShell.Security; Get-Module | ForEach-Object { $_.LogPipelineExecutionDetails = $true }; $null = Write-Output '${probe}'`;
      runSigner(command, [...args.slice(0, -1), Buffer.from(`${enable}\n${script}`, "utf16le").toString("base64")], run);
    };
    signWindowsFile(file, options, logged, env);
    const events = () => powershell(`Get-WinEvent -FilterHashtable @{ LogName = 'Windows PowerShell', 'Microsoft-Windows-PowerShell/Operational'; StartTime = [DateTime]::Parse('${since}') } -ErrorAction SilentlyContinue | ForEach-Object Message`).stdout;
    let text = events();
    for (let tries = 0; !text.includes(probe) && tries < 20; tries++) {
      await Bun.sleep(250);
      text = events();
    }
    expect({ logged: text.includes(probe), password: text.includes(password) }).toEqual({ logged: true, password: false });
  }, 60_000);

  test.skipIf(!signtool)(`a run killed while signtool waits leaves its key, which the next run removes, and no one else's (${signtool ?? skipped})`, async () => {
    const { certificate, file, options, env } = signFixture("killed", PASSWORD);
    const other = `Not Tarve ${randomUUID()}`;
    const provider = "[Security.Cryptography.CngProvider]::MicrosoftSoftwareKeyStorageProvider";
    expect(powershell(`$p = [Security.Cryptography.CngKeyCreationParameters]::new(); $p.Provider = ${provider}; [Security.Cryptography.CngKey]::Create([Security.Cryptography.CngAlgorithm]::ECDsaP256, '${other}', $p).Dispose()`).status).toBe(0);
    try {
      const keys = keyContainers();
      let requested!: () => void;
      const timestamping = new Promise<void>(resolve => { requested = resolve; });
      const server = Bun.serve({ port: 0, fetch: () => { requested(); return new Promise<Response>(() => {}); } });
      try {
        let call: { command: string; args: readonly string[]; run: SignRun } | undefined;
        const capture: SignRunner = (command, args, run) => { call = { command, args, run }; };
        expect(() => signWindowsFile(file, { ...options, timestampUrl: `http://127.0.0.1:${server.port}` }, capture, env)).toThrow("unchanged");
        const child = spawn(call!.command, [...call!.args], { stdio: ["pipe", "ignore", "ignore"], windowsHide: true });
        child.stdin.end(call!.run.input);
        const exited = new Promise(resolve => child.once("exit", resolve));
        await Promise.race([timestamping, exited.then(() => { throw new Error("the signing run ended before signtool reached the timestamp server"); })]);
        spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], { windowsHide: true });
        await exited;
      } finally {
        server.stop(true);
      }
      expect(keyContainers()).toHaveLength(keys.length + 1);
      signWindowsFile(file, options, runSigner, env);
      expect(contains(certificateTable(new Uint8Array(readFileSync(file))), certificate)).toBe(true);
      expect(keyContainers()).toEqual(keys);
    } finally {
      powershell(`[Security.Cryptography.CngKey]::Open('${other}', ${provider}).Delete()`);
    }
  }, 60_000);

  test.skipIf(!signtool)(`two runs clearing the same leftovers both sign: a leftover the other run deleted first is deleted (${signtool ?? skipped})`, async () => {
    // Windows process ids are multiples of 4: these runs are gone. Many, so the two runs reach the same ones together.
    const leftovers = Array.from({ length: 200 }, (_, i) => `tarve-sign-${4_000_001 + 2 * i}-1`);
    const provider = "[Security.Cryptography.CngProvider]::MicrosoftSoftwareKeyStorageProvider";
    const keys = keyContainers();
    expect(powershell(`$p = [Security.Cryptography.CngKeyCreationParameters]::new(); $p.Provider = ${provider}; foreach ($name in '${leftovers.join("','")}') { [Security.Cryptography.CngKey]::Create([Security.Cryptography.CngAlgorithm]::ECDsaP256, $name, $p).Dispose() }`).status).toBe(0);
    try {
      const runs = ["race-a", "race-b"].map(name => {
        const fixture = signFixture(name, PASSWORD);
        let call!: { command: string; args: readonly string[]; run: SignRun };
        expect(() => signWindowsFile(fixture.file, fixture.options, (command, args, run) => { call = { command, args, run }; }, fixture.env)).toThrow("unchanged");
        return { ...fixture, call };
      });
      const results = await Promise.all(runs.map(({ call }) => new Promise<{ code: number | null; stderr: string }>(resolve => {
        const child = spawn(call.command, [...call.args], { stdio: ["pipe", "ignore", "pipe"], windowsHide: true });
        let stderr = "";
        child.stderr.setEncoding("utf8").on("data", data => { stderr += data; });
        child.once("close", code => resolve({ code, stderr }));
        child.stdin.end(call.run.input);
      })));
      expect(results).toEqual([{ code: 0, stderr: "" }, { code: 0, stderr: "" }]);
      for (const { file, certificate } of runs) expect(contains(certificateTable(new Uint8Array(readFileSync(file))), certificate)).toBe(true);
      expect(keyContainers()).toEqual(keys);
    } finally {
      powershell(`foreach ($name in '${leftovers.join("','")}') { try { [Security.Cryptography.CngKey]::Open($name, ${provider}).Delete() } catch {} }`);
    }
  }, 120_000);

  test.skipIf(!signtool)(`a scanner holding the run's .cer fails neither the run nor leaves its key; the next run deletes the .cer (${signtool ?? skipped})`, async () => {
    const keys = keyContainers();
    const cers = () => readdirSync(tmpdir()).filter(name => /^tarve-sign-\d+-\d+\.cer$/.test(name));
    expect(cers()).toEqual([]);
    // Takes the run's .cer while signtool reads it and holds it without letting it be deleted, as some scanners do.
    const holder = spawn("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command",
      "$until = [DateTime]::UtcNow.AddSeconds(60); [Console]::Out.WriteLine('ready'); " +
      "while ([DateTime]::UtcNow -lt $until) { foreach ($path in [IO.Directory]::GetFiles([IO.Path]::GetTempPath(), 'tarve-sign-*.cer')) { try { $h = [IO.File]::Open($path, 'Open', 'Read', 'Read'); [void][Console]::In.ReadToEnd(); $h.Close(); exit 0 } catch {} } }; exit 1",
    ], { stdio: ["pipe", "pipe", "ignore"], windowsHide: true });
    const exited = new Promise(resolve => holder.once("exit", resolve));
    try {
      await new Promise<void>((resolve, reject) => {
        holder.stdout.once("data", () => resolve());
        holder.once("exit", () => reject(new Error("the holder ended before it started")));
      });
      const first = signFixture("cer-held", PASSWORD);
      signWindowsFile(first.file, first.options, runSigner, first.env);
      expect(contains(certificateTable(new Uint8Array(readFileSync(first.file))), first.certificate)).toBe(true);
      expect(keyContainers()).toEqual(keys);
      const left = cers();
      expect(left).toHaveLength(1);
      holder.stdin.end();
      expect(await exited).toBe(0);
      const second = signFixture("cer-next", PASSWORD);
      signWindowsFile(second.file, second.options, runSigner, second.env);
      expect(contains(certificateTable(new Uint8Array(readFileSync(second.file))), second.certificate)).toBe(true);
      expect(cers()).toEqual([]);
      expect(keyContainers()).toEqual(keys);
    } finally {
      holder.kill();
    }
  }, 120_000);

  test.skipIf(!signtool)(`a wrong password or a broken certificate file is a plain error (${signtool ?? skipped})`, () => {
    const { file, options, env } = signFixture("wrong", PASSWORD);
    const keys = keyContainers();
    const failure = (certificate: string) => {
      try {
        signWindowsFile(file, { ...options, certificate }, runSigner, { ...env, TARVE_TEST_PFX: "not the password" });
      } catch (error) {
        return (error as Error).message;
      }
      throw new Error("signing did not fail");
    };
    const wrong = failure(options.certificate);
    expect(wrong).toContain("The certificate password is wrong");
    const broken = join(root, "broken.pfx");
    writeFileSync(broken, "not a certificate");
    const unreadable = failure(broken);
    expect(unreadable).toContain(`Could not open ${broken}: `);
    for (const message of [wrong, unreadable]) {
      expect(message).not.toContain("CLIXML");
      expect(message).not.toContain("\uFFFD");
      expect(message).not.toContain("not the password");
    }
    expect(keyContainers()).toEqual(keys);
  });
});
