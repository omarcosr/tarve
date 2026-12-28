// Authenticode signing for `tarve package` and `tarve release`: the Windows executable (and a Go
// app's runtime) before it is packed, the .msix makeappx writes and the setup installer. The
// certificate is a PKCS#12 file (.pfx); its password comes from the environment variable the
// configuration names and reaches the signer on stdin, never on a command line, in a file or in a
// certificate store. signtool (Windows SDK) on Windows, osslsigncode elsewhere.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { closeSync, existsSync, mkdtempSync, openSync, readFileSync, readSync, readdirSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, delimiter, join, resolve } from "node:path";
import { findPackageRoot } from "./src/plugins/discovery";
import { appManifest } from "./app-manifest";

export interface WindowsSignOptions {
  /** PKCS#12 certificate file (.pfx or .p12). */
  certificate: string;
  /** Name of the environment variable holding the certificate's password (never the password itself). */
  passwordEnv?: string;
  /** RFC 3161 timestamp server, e.g. `http://timestamp.digicert.com`; without one the signature expires with the certificate. */
  timestampUrl?: string;
  /** signtool.exe or osslsigncode; default: TARVE_SIGNTOOL, then signtool (PATH, Windows SDK) on Windows, then osslsigncode on PATH. */
  tool?: string;
}

export interface SignRun {
  /** Masked as *** in what the tool reports. */
  secrets: readonly string[];
  /** Written to the tool's stdin (the password, never an argument). */
  input?: string;
  /** The tool named in errors (default: the command's file name). */
  label?: string;
}

/** Runs the signing tool and throws when it fails. Injectable for tests. */
export type SignRunner = (command: string, args: readonly string[], run: SignRun) => void;

const ENV_NAME = /^[A-Za-z_][A-Za-z0-9_]*$/;

export const runSigner: SignRunner = (command, args, { secrets, input, label = basename(command) }) => {
  const result = spawnSync(command, [...args], { encoding: "utf8", windowsHide: true, input: input ?? "" });
  const mask = (text: string) => secrets.reduce((masked, secret) => secret ? masked.replaceAll(secret, "***") : masked, text);
  if (result.error) throw new Error(`Could not run ${label}: ${mask(result.error.message)}`);
  if (result.status !== 0) throw new Error(`${label} failed (exit ${result.status}): ${mask(`${result.stdout ?? ""}${result.stderr ?? ""}`.trim())}`);
};

/**
 * Signing settings: package.json `tarve.windows.sign` (`{ "certificate": "cert.pfx", "passwordEnv":
 * "CODESIGN_PASSWORD", "timestampUrl": "…" }`, paths relative to it), then `overrides` (flags, paths
 * relative to the working directory). Undefined when no certificate is set.
 */
export function windowsSignConfig(entrypoint: string, overrides: Partial<WindowsSignOptions> = {}): WindowsSignOptions | undefined {
  const found = appManifest(entrypoint, findPackageRoot);
  const root = found?.root;
  const source = found?.source ?? "package.json";
  const config = (found?.manifest as { tarve?: { windows?: { sign?: unknown } } } | undefined)?.tarve?.windows?.sign;
  const fromPackage: Partial<WindowsSignOptions> = {};
  if (config !== undefined) {
    if (!config || typeof config !== "object" || Array.isArray(config)) throw new TypeError(`${source} tarve.windows.sign must be an object`);
    const fields = config as Record<string, unknown>;
    if ("password" in fields) throw new TypeError(`${source} tarve.windows.sign.password is not read: keep the password in an environment variable and name it in passwordEnv`);
    for (const key of ["certificate", "passwordEnv", "timestampUrl", "tool"] as const) {
      const value = fields[key];
      if (value === undefined) continue;
      if (typeof value !== "string" || !value.trim()) throw new TypeError(`${source} tarve.windows.sign.${key} must be a non-empty string`);
      fromPackage[key] = key === "certificate" || (key === "tool" && /[\\/]/.test(value)) ? resolve(root!, value) : value;
    }
  }
  const flags = Object.fromEntries(Object.entries(overrides).filter(([, value]) => value !== undefined)) as Partial<WindowsSignOptions>;
  if (flags.certificate) flags.certificate = resolve(flags.certificate);
  const merged = { ...fromPackage, ...flags };
  if (!merged.certificate) {
    if (merged.passwordEnv || merged.timestampUrl) throw new TypeError("Windows signing needs a certificate (tarve.windows.sign.certificate or --certificate)");
    return undefined;
  }
  if (merged.passwordEnv !== undefined && !ENV_NAME.test(merged.passwordEnv)) {
    throw new TypeError("tarve.windows.sign.passwordEnv must be the name of an environment variable (letters, digits and _), not the password");
  }
  if (merged.timestampUrl !== undefined && !/^https?:\/\//i.test(merged.timestampUrl)) throw new TypeError(`Invalid timestamp URL: ${merged.timestampUrl}`);
  return merged as WindowsSignOptions;
}

function onPath(name: string, env: NodeJS.ProcessEnv): string | undefined {
  for (const directory of (env.PATH ?? env.Path ?? "").split(delimiter)) {
    if (directory && existsSync(join(directory, name))) return join(directory, name);
  }
  return undefined;
}

/** The signing tool `explicit` or TARVE_SIGNTOOL names, when one does; undefined otherwise. */
export function chosenSignTool(explicit?: string, env: NodeJS.ProcessEnv = process.env): string | undefined {
  return explicit || env.TARVE_SIGNTOOL || undefined;
}

/**
 * The signing tool: `explicit`, TARVE_SIGNTOOL (a path, or a name looked up on PATH), else signtool
 * (PATH, newest Windows SDK) on Windows, then osslsigncode on PATH. Undefined when it is not there.
 */
export function findSignTool(explicit?: string, env: NodeJS.ProcessEnv = process.env): string | undefined {
  const chosen = chosenSignTool(explicit, env);
  if (chosen) {
    if (/[\\/]/.test(chosen)) return existsSync(chosen) ? resolve(chosen) : undefined;
    return onPath(chosen, env) ?? (process.platform === "win32" && !/\.exe$/i.test(chosen) ? onPath(`${chosen}.exe`, env) : undefined);
  }
  if (process.platform === "win32") {
    const path = onPath("signtool.exe", env);
    if (path) return path;
    const kits = join(env["ProgramFiles(x86)"] ?? "C:\\Program Files (x86)", "Windows Kits", "10", "bin");
    if (existsSync(kits)) {
      const versions = readdirSync(kits).filter(name => /^\d+\./.test(name)).sort((a, b) => b.localeCompare(a, undefined, { numeric: true }));
      for (const version of versions) {
        const candidate = join(kits, version, process.arch === "arm64" ? "arm64" : "x64", "signtool.exe");
        if (existsSync(candidate)) return candidate;
      }
    }
  }
  return onPath(process.platform === "win32" ? "osslsigncode.exe" : "osslsigncode", env);
}

/** Whether `file` is a txiki.js executable, which cannot carry an Authenticode signature. */
export function assertSignable(file: string): void {
  if (isTxikiExecutable(file)) {
    throw new Error(`${basename(file)} is a txiki.js executable, which cannot carry an Authenticode signature (its bytecode trailer must end the file): build it with --runtime bun or node to sign it.`);
  }
}

const powershellString = (value: string) => `'${value.replace(/['\u2018\u2019\u201a\u201b]/g, "$&$&")}'`;

/**
 * signtool reads a .pfx password only from its command line and a key only from a persisted
 * container, so the certificate is opened here instead: Windows PowerShell reads the password from
 * stdin and gives it to .NET alone (a cmdlet's parameters reach module logging), opens the .pfx with
 * an in-memory key, copies that key into a container of the user's key storage provider named
 * `tarve-sign-<PowerShell pid>-<its start time>`, and signtool signs with the public certificate and
 * that container (`/f cert.cer /csp … /kc …`); the container is deleted after, then the .cer. A run
 * killed before that leaves both, so each run first deletes the ones whose PowerShell is gone.
 */
function signtoolScript(tool: string, certificate: string, file: string, timestampUrl: string | undefined): string {
  const q = powershellString;
  return [
    "$ErrorActionPreference = 'Stop'",
    "$ProgressPreference = 'SilentlyContinue'",
    "if ($ExecutionContext.SessionState.LanguageMode -ne 'FullLanguage') { \"Windows PowerShell runs in $($ExecutionContext.SessionState.LanguageMode) here, which cannot open the certificate: sign on a machine without a PowerShell language restriction.\"; exit 1 }",
    "[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)",
    "$Marshal = [Runtime.InteropServices.Marshal]",
    "$provider = 'Microsoft Software Key Storage Provider'",
    "$code = 1",
    "$storage = [IntPtr]::Zero",
    "$buffers = [Collections.Generic.List[object]]::new()",
    "try {",
    "  $type = [AppDomain]::CurrentDomain.DefineDynamicAssembly([Reflection.AssemblyName]::new('TarveSign'), 'Run').DefineDynamicModule('TarveSign').DefineType('TarveSign', 'Public, Class')",
    "  $out = [IntPtr].MakeByRefType()",
    "  foreach ($import in @(",
    "    @('NCryptOpenStorageProvider', @($out, [string], [int])),",
    "    @('NCryptEnumKeys', @([IntPtr], [IntPtr], $out, $out, [int])),",
    "    @('NCryptFreeBuffer', @([IntPtr])),",
    "    @('NCryptOpenKey', @([IntPtr], $out, [string], [int], [int])),",
    "    @('NCryptDeleteKey', @([IntPtr], [int])),",
    "    @('NCryptFreeObject', @([IntPtr])),",
    "    @('NCryptExportKey', @([IntPtr], [IntPtr], [string], [IntPtr], [byte[]], [int], [int].MakeByRefType(), [int])),",
    "    @('NCryptImportKey', @([IntPtr], [IntPtr], [string], [IntPtr], $out, [byte[]], [int], [int])))) {",
    "    $type.DefinePInvokeMethod($import[0], 'ncrypt.dll', 'Public, Static, PinvokeImpl', 'Standard', [int], [Type[]]$import[1], 'Winapi', 'Unicode').SetImplementationFlags('PreserveSig')",
    "  }",
    "  $native = $type.CreateType()",
    "  function Check([int]$status, [string]$doing) { if ($status -ne 0) { throw ($doing + ': ' + [ComponentModel.Win32Exception]::new($status).Message) } }",
    "  function Remove-Container([string]$name) {",
    "    $key = [IntPtr]::Zero",
    "    if ($native::NCryptOpenKey($storage, [ref]$key, $name, 0, 0x40) -eq 0) {",
    "      $status = $native::NCryptDeleteKey($key, 0x40)",
    "      if ($status -ne 0) { [void]$native::NCryptFreeObject($key); Check $status ('Deleting the key container ' + $name) }",
    "    }",
    // The certificate is public: one a scanner still holds is left for a later run to delete.
    "    try { [IO.File]::Delete([IO.Path]::Combine([IO.Path]::GetTempPath(), $name + '.cer')) } catch {}",
    "  }",
    "  function Unmanaged([byte[]]$data) { $pointer = $Marshal::AllocHGlobal($data.Length); $buffers.Add(@($pointer, $data.Length)); $Marshal::Copy($data, 0, $pointer, $data.Length); $pointer }",
    "  function Parameters([object[]]$list) {",
    "    $size = 8 + [IntPtr]::Size",
    "    $array = Unmanaged ([byte[]]::new($size * $list.Count))",
    "    for ($i = 0; $i -lt $list.Count; $i++) {",
    "      $Marshal::WriteInt32($array, $i * $size, $list[$i][1].Length)",
    "      $Marshal::WriteInt32($array, $i * $size + 4, $list[$i][0])",
    "      $Marshal::WriteIntPtr($array, $i * $size + 8, (Unmanaged $list[$i][1]))",
    "    }",
    "    $description = Unmanaged ([byte[]]::new($size))",
    "    $Marshal::WriteInt32($description, 4, $list.Count)",
    "    $Marshal::WriteIntPtr($description, 8, $array)",
    "    $description",
    "  }",
    "  Check $native::NCryptOpenStorageProvider([ref]$storage, $provider, 0) ('Opening the ' + $provider)",
    "  $names = [Collections.Generic.List[string]]::new()",
    "  $item = [IntPtr]::Zero; $state = [IntPtr]::Zero",
    "  while ($native::NCryptEnumKeys($storage, [IntPtr]::Zero, [ref]$item, [ref]$state, 0x40) -eq 0) {",
    "    $names.Add($Marshal::PtrToStringUni($Marshal::ReadIntPtr($item)))",
    "    [void]$native::NCryptFreeBuffer($item)",
    "  }",
    "  if ($state -ne [IntPtr]::Zero) { [void]$native::NCryptFreeBuffer($state) }",
    "  foreach ($path in [IO.Directory]::GetFiles([IO.Path]::GetTempPath(), 'tarve-sign-*.cer')) { $leftover = [IO.Path]::GetFileNameWithoutExtension($path); if (-not $names.Contains($leftover)) { $names.Add($leftover) } }",
    "  foreach ($name in $names) {",
    "    if ($name -notmatch '^tarve-sign-(\\d+)-(\\d+)$') { continue }",
    // A start time this user may not read (an elevated run's) keeps the container. A leftover this run
    // cannot delete (one another run is deleting, say) is not its failure: a later run deletes it.
    "    try {",
    "      $owner = $null",
    "      try { $owner = [Diagnostics.Process]::GetProcessById([int]$Matches[1]) } catch {}",
    "      if (-not $owner -or $owner.StartTime.ToFileTimeUtc() -ne [long]$Matches[2]) { Remove-Container $name }",
    "    } catch {}",
    "  }",
    "  $password = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String([Console]::In.ReadToEnd().Trim()))",
    "  try {",
    `    $cert = [System.Security.Cryptography.X509Certificates.X509Certificate2]::new(${q(certificate)}, $password, [Security.Cryptography.X509Certificates.X509KeyStorageFlags]'EphemeralKeySet, Exportable')`,
    "  } catch {",
    "    $cause = $_.Exception; while ($cause.InnerException) { $cause = $cause.InnerException }",
    `    if ($cause.HResult -eq -2147024810) { throw ${q(`The certificate password is wrong: the variable passwordEnv names does not open ${certificate}.`)} }`,
    `    throw (${q(`Could not open ${certificate}: `)} + $cause.Message)`,
    "  } finally { $password = $null }",
    "  $key = [Security.Cryptography.X509Certificates.RSACertificateExtensions]::GetRSAPrivateKey($cert)",
    "  if (-not $key) { $key = [Security.Cryptography.X509Certificates.ECDsaCertificateExtensions]::GetECDsaPrivateKey($cert) }",
    "  if (-not $key) { throw 'The certificate file holds no private key.' }",
    // The in-memory key exports only encrypted (PKCS#8, 3DES), with a random secret that never leaves this process.
    "  $random = [byte[]]::new(40); [Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($random)",
    "  $secret = [Text.Encoding]::Unicode.GetBytes([Convert]::ToBase64String($random, 0, 32) + [char]0)",
    "  $pbe = [byte[]]([BitConverter]::GetBytes([int]2048) + [BitConverter]::GetBytes([int]8) + $random[32..39])",
    "  $export = Parameters @(@(46, $secret), @(41, [Text.Encoding]::ASCII.GetBytes('1.2.840.113549.1.12.1.3' + [char]0)), @(42, $pbe))",
    "  $size = 0",
    "  $handle = $key.Key.Handle.DangerousGetHandle()",
    "  Check $native::NCryptExportKey($handle, [IntPtr]::Zero, 'PKCS8_PRIVATEKEY', $export, $null, 0, [ref]$size, 0x40) 'Reading the certificate key'",
    "  $blob = [byte[]]::new($size)",
    "  Check $native::NCryptExportKey($handle, [IntPtr]::Zero, 'PKCS8_PRIVATEKEY', $export, $blob, $blob.Length, [ref]$size, 0x40) 'Reading the certificate key'",
    "  $container = 'tarve-sign-' + $PID + '-' + [Diagnostics.Process]::GetCurrentProcess().StartTime.ToFileTimeUtc()",
    "  $imported = [IntPtr]::Zero",
    "  Check $native::NCryptImportKey($storage, [IntPtr]::Zero, 'PKCS8_PRIVATEKEY', (Parameters @(@(46, $secret), @(45, [Text.Encoding]::Unicode.GetBytes($container + [char]0)))), [ref]$imported, $blob, $size, 0x40) ('Creating the key container ' + $container)",
    "  [void]$native::NCryptFreeObject($imported)",
    "  [Array]::Clear($blob, 0, $blob.Length); [Array]::Clear($secret, 0, $secret.Length)",
    "  $cer = [IO.Path]::Combine([IO.Path]::GetTempPath(), $container + '.cer')",
    "  [IO.File]::WriteAllBytes($cer, $cert.RawData)",
    `  & ${q(tool)} sign /fd sha256 /f $cer /csp $provider /kc $container ${timestampUrl ? `/tr ${q(timestampUrl)} /td sha256 ` : ""}${q(file)}`,
    "  $code = $LASTEXITCODE",
    "} catch {",
    "  $cause = $_.Exception; while ($cause.InnerException) { $cause = $cause.InnerException }",
    "  [Console]::Error.WriteLine($cause.Message)",
    "  $code = 1",
    "} finally {",
    "  if ($container) { try { Remove-Container $container } catch { [Console]::Error.WriteLine($_.Exception.Message); $code = 1 } }",
    "  foreach ($buffer in $buffers) { $Marshal::Copy([byte[]]::new($buffer[1]), 0, $buffer[0], $buffer[1]); $Marshal::FreeHGlobal($buffer[0]) }",
    "  if ($storage -ne [IntPtr]::Zero) { [void]$native::NCryptFreeObject($storage) }",
    "}",
    "exit $code",
  ].join("\n");
}

/** Whether the file at `path` is a txiki.js executable: its bytecode trailer must end the file, so a signature appended after it would break it. */
function isTxikiExecutable(path: string): boolean {
  const size = statSync(path).size;
  if (size < 12) return false;
  const trailer = new Uint8Array(8);
  const fd = openSync(path, "r");
  try { readSync(fd, trailer, 0, 8, size - 12); } finally { closeSync(fd); }
  return new TextDecoder().decode(trailer) === "tx1k1.js";
}

const sha256 = (path: string) => createHash("sha256").update(readFileSync(path)).digest("hex");

const pause = new Int32Array(new SharedArrayBuffer(4));

/**
 * Moves `source` to `destination`, replacing it. Windows refuses a rename over a file another
 * process has open (an antivirus scan, the search indexer, a sync client), even one that lets it be
 * deleted, so the destination is deleted first. A process that opened either file without letting
 * it be deleted holds it until it is done with it: tried again every 100 ms until 5 s have passed
 * since the first try (a try under way then still ends; Node takes about 110 ms to fail a delete).
 * The 5 s is what a build waits on one held file before failing with the error, not a measured scan
 * time: antivirus has been seen holding new files for up to a minute (graceful-fs retries renames
 * for 60 s for that), and a holder that slow fails the build here.
 */
export function moveOver(source: string, destination: string): void {
  if (process.platform !== "win32") return renameSync(source, destination);
  const deadline = performance.now() + 5_000;
  for (;;) {
    try {
      rmSync(destination, { force: true });
      renameSync(source, destination);
      return;
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code;
      const left = deadline - performance.now();
      if (left <= 0 || (code !== "EBUSY" && code !== "EPERM")) throw error;
      Atomics.wait(pause, 0, 0, Math.min(100, left));
    }
  }
}

/**
 * Deletes `path` (a file or folder), which a step that failed with `error` left, and throws `error`.
 * A file another process still holds cannot go yet: the error then says it is left instead of
 * being replaced.
 */
export function discardAfter(error: unknown, path: string): never {
  try {
    rmSync(path, { recursive: true, force: true });
  } catch (removal) {
    if (error instanceof Error) error.message += ` (${path} is left behind: ${(removal as Error).message})`;
  }
  throw error;
}

/**
 * Deletes `path` (a file or folder), which a step that worked left. A file another process still
 * holds cannot go yet: it is left behind, which stderr says, and what worked stands.
 */
export function discard(path: string): void {
  try {
    rmSync(path, { recursive: true, force: true });
  } catch (removal) {
    console.warn(`Tarve: ${path} is left behind: ${(removal as Error).message}`);
  }
}

/** Signs `file` (an .exe, .dll or .msix) in place with Authenticode (SHA-256). */
export function signWindowsFile(file: string, options: WindowsSignOptions, run: SignRunner = runSigner, env: NodeJS.ProcessEnv = process.env): void {
  assertSignable(file);
  if (!existsSync(options.certificate)) throw new Error(`Signing certificate not found: ${options.certificate}`);
  let password: string | undefined;
  if (options.passwordEnv !== undefined) {
    password = env[options.passwordEnv];
    // Not named: a password put in passwordEnv by mistake must not reach the console.
    if (password === undefined) throw new Error("The certificate password variable that tarve.windows.sign.passwordEnv (or --password-env) names is not set");
  }
  const tool = findSignTool(options.tool, env);
  const chosen = chosenSignTool(options.tool, env);
  if (!tool) {
    throw new Error(chosen
      ? `The signing tool ${chosen} was not found (tarve.windows.sign.tool or TARVE_SIGNTOOL)`
      : "No Authenticode signing tool found: install the Windows SDK (signtool) or osslsigncode, or set TARVE_SIGNTOOL.");
  }
  const before = sha256(file);
  const secrets = password ? [password] : [];
  if (/osslsigncode/i.test(basename(tool))) {
    const signed = `${file}.signed`;
    rmSync(signed, { force: true });
    try {
      run(tool, [
        "sign", "-pkcs12", options.certificate, ...(password !== undefined ? ["-readpass", process.platform === "win32" ? "-" : "/dev/stdin"] : []), "-h", "sha256",
        ...(options.timestampUrl ? ["-ts", options.timestampUrl] : []), "-in", file, "-out", signed,
      ], { secrets, input: password });
      moveOver(signed, file);
    } catch (error) {
      discardAfter(error, signed);
    }
  } else if (password === undefined) {
    run(tool, ["sign", "/fd", "sha256", "/f", options.certificate, ...(options.timestampUrl ? ["/tr", options.timestampUrl, "/td", "sha256"] : []), file], { secrets });
  } else {
    const powershell = join(env.SystemRoot ?? "C:\\Windows", "System32", "WindowsPowerShell", "v1.0", "powershell.exe");
    const script = Buffer.from(signtoolScript(tool, resolve(options.certificate), resolve(file), options.timestampUrl), "utf16le").toString("base64");
    const input = Buffer.from(password, "utf8").toString("base64");
    run(powershell, ["-NoProfile", "-NonInteractive", "-EncodedCommand", script], { secrets: [...secrets, input], input, label: basename(tool) });
  }
  if (sha256(file) === before) throw new Error(`${basename(tool)} left ${basename(file)} unchanged: it was not signed`);
  const head = new Uint8Array(2);
  const fd = openSync(file, "r");
  try { readSync(fd, head, 0, 2, 0); } finally { closeSync(fd); }
  if (!/\.msix$|\.appx$/i.test(file) && (head[0] !== 0x4d || head[1] !== 0x5a)) throw new Error(`Signing broke ${basename(file)}: it is no longer a Windows executable`);
}

/** `bytes` (a file named `name`) signed in a temporary copy. */
export function signedWindowsBytes(bytes: Uint8Array, name: string, options: WindowsSignOptions, run: SignRunner = runSigner): Uint8Array {
  const directory = mkdtempSync(join(tmpdir(), "tarve-sign-"));
  let signed: Uint8Array;
  try {
    const path = join(directory, name);
    writeFileSync(path, bytes);
    signWindowsFile(path, options, run);
    signed = new Uint8Array(readFileSync(path));
  } catch (error) {
    discardAfter(error, directory);
  }
  discard(directory);
  return signed;
}
