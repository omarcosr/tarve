import { dlopen } from "tjs:ffi";
import { readFileSync } from "./fs";

declare const TARVE_TXIKI_PLATFORM: "win32" | "linux" | "darwin";
const windows = TARVE_TXIKI_PLATFORM === "win32";
const darwin = TARVE_TXIKI_PLATFORM === "darwin";

interface TjsSystem {
  cpus: { model: string; speed: number; times: { user: number; nice: number; sys: number; idle: number; irq: number } }[];
  loadAvg: [number, number, number];
  uptime: number;
  networkInterfaces: { name: string; address: string; netmask: string; mac: string; internal: boolean; scopeId?: number }[];
  userInfo: { userName: string; userId: number; groupId: number; shell: string | null; homeDir: string };
}
const system = () => (tjs as unknown as { system: TjsSystem }).system;

export const EOL = windows ? "\r\n" : "\n";
export function tmpdir(): string { return tjs.tmpDir; }
export function homedir(): string { return tjs.homeDir; }
export function hostname(): string { return (tjs as unknown as { hostName: string }).hostName; }
export function platform(): string { return TARVE_TXIKI_PLATFORM; }
export function type(): string { return windows ? "Windows_NT" : darwin ? "Darwin" : "Linux"; }
export function arch(): string { return process.arch; }
export function cpus() { return system().cpus; }
export function availableParallelism(): number { return Math.max(1, system().cpus.length); }
export function loadavg(): number[] { return [...system().loadAvg]; }
export function uptime(): number { return system().uptime; }
export function userInfo() {
  const info = system().userInfo;
  return { username: info.userName, uid: info.userId, gid: info.groupId, shell: info.shell, homedir: info.homeDir };
}
export function networkInterfaces() {
  const out: Record<string, object[]> = {};
  for (const { name, ...entry } of system().networkInterfaces) {
    (out[name] ??= []).push({ ...entry, family: entry.address.includes(":") ? "IPv6" : "IPv4", cidr: null });
  }
  return out;
}

let kernel: ReturnType<typeof loadKernel> | undefined;
function loadKernel() {
  return dlopen("kernel32.dll", { GlobalMemoryStatusEx: { args: ["buffer"], returns: "i32" } }).symbols;
}

let libSystem: ReturnType<typeof loadSystem> | undefined;
function loadSystem() {
  return dlopen("libSystem.B.dylib", {
    sysctlbyname: { args: ["string", "buffer", "buffer", "size_t", "size_t"], returns: "i32" },
    mach_host_self: { args: [], returns: "u32" },
    host_statistics: { args: ["u32", "i32", "buffer", "buffer"], returns: "i32" },
    getpagesize: { args: [], returns: "i32" },
  }).symbols;
}

/** macOS: the value of sysctl `name`, as its bytes. */
function sysctl(name: string): Uint8Array {
  const value = new Uint8Array(256);
  const length = new DataView(new ArrayBuffer(8));
  length.setBigUint64(0, BigInt(value.length), true);
  if ((libSystem ??= loadSystem()).sysctlbyname(name, value, new Uint8Array(length.buffer), 0, 0) !== 0) throw new Error(`sysctl ${name} failed`);
  return value.subarray(0, Number(length.getBigUint64(0, true)));
}

/** [total, available] physical memory in bytes. */
function memory(): [number, number] {
  if (windows) {
    // MEMORYSTATUSEX: dwLength at 0, ullTotalPhys at 8, ullAvailPhys at 16.
    const status = new Uint8Array(64);
    const view = new DataView(status.buffer);
    view.setUint32(0, 64, true);
    (kernel ??= loadKernel()).GlobalMemoryStatusEx(status);
    return [Number(view.getBigUint64(8, true)), Number(view.getBigUint64(16, true))];
  }
  if (darwin) {
    // hw.memsize is a u64; free memory is host_statistics' free_count (HOST_VM_INFO = 2, the first
    // u32 of vm_statistics) times the page size, as Node.js reads it.
    const total = new DataView(sysctl("hw.memsize").slice().buffer).getBigUint64(0, true);
    const system = libSystem!;
    const statistics = new Uint8Array(128);
    const count = new Uint8Array(4);
    new DataView(count.buffer).setUint32(0, statistics.length / 4, true);
    const free = system.host_statistics(system.mach_host_self(), 2, statistics, count) === 0 ? new DataView(statistics.buffer).getUint32(0, true) * system.getpagesize() : 0;
    return [Number(total), free];
  }
  const info = readFileSync("/proc/meminfo", "utf8") as string;
  const kib = (key: string) => Number(new RegExp(`^${key}:\\s+(\\d+)`, "m").exec(info)?.[1] ?? 0) * 1024;
  return [kib("MemTotal"), kib("MemAvailable")];
}

export function totalmem(): number { return memory()[0]; }
export function freemem(): number { return memory()[1]; }

/** Kernel version, e.g. "10.0.26100" on Windows (RtlGetVersion is not shimmed by compatibility modes), "24.1.0" on macOS. */
export function release(): string {
  if (darwin) return new TextDecoder().decode(sysctl("kern.osrelease")).replace(/\0+$/, "");
  if (!windows) return (readFileSync("/proc/sys/kernel/osrelease", "utf8") as string).trim();
  const info = new Uint8Array(276);
  const view = new DataView(info.buffer);
  view.setUint32(0, 276, true);
  dlopen("ntdll.dll", { RtlGetVersion: { args: ["buffer"], returns: "i32" } }).symbols.RtlGetVersion(info);
  return `${view.getUint32(4, true)}.${view.getUint32(8, true)}.${view.getUint32(12, true)}`;
}

export default { EOL, arch, availableParallelism, cpus, freemem, homedir, hostname, loadavg, networkInterfaces, platform, release, tmpdir, totalmem, type, uptime, userInfo };
