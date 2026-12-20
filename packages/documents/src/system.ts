// Windows' ReplaceFileW, which node:fs does not offer, through the runtime's FFI (@tarve/core's
// openPluginLibrary, on Bun, Node.js and txiki.js alike). kernel32 opens on first use.
import { openPluginLibrary, type PluginLibrary } from "@tarve/core";

const KERNEL32 = {
  ReplaceFileW: { args: ["buffer", "buffer", "ptr", "u32", "ptr", "ptr"], returns: "i32" },
  GetLastError: { args: [], returns: "u32" },
} as const;

const WINDOWS_CODES: Record<number, string> = { 2: "ENOENT", 3: "ENOENT", 5: "EPERM", 32: "EBUSY", 33: "EBUSY", 1175: "EPERM" };

let kernel32: PluginLibrary<typeof KERNEL32> | undefined;

function windows(): PluginLibrary<typeof KERNEL32> {
  return kernel32 ??= openPluginLibrary("kernel32.dll", KERNEL32, "@tarve/documents");
}

/**
 * A NUL-terminated UTF-16 path, `\\?\`-prefixed so that long paths work too, as the bytes a
 * `buffer` argument takes (txiki.js accepts only a Uint8Array there).
 */
function wide(path: string): Uint8Array {
  const full = path.startsWith("\\\\") ? `\\\\?\\UNC\\${path.slice(2)}` : `\\\\?\\${path}`;
  const units = new Uint16Array(full.length + 1);
  for (let index = 0; index < full.length; index++) units[index] = full.charCodeAt(index);
  return new Uint8Array(units.buffer);
}

function windowsError(syscall: string, path: string): Error {
  const errno = windows().symbols.GetLastError();
  const code = WINDOWS_CODES[errno] ?? "EIO";
  return Object.assign(new Error(`${code}: ${syscall} '${path}' (Windows error ${errno})`), { code, errno, syscall, path });
}

/**
 * Windows: `target` takes the data of `replacement` (which goes), keeping its own attributes
 * (hidden…), ACLs, creation time and streams. Fails when they cannot be kept.
 */
export function replaceFile(target: string, replacement: string): void {
  if (!windows().symbols.ReplaceFileW(wide(target), wide(replacement), null, 0, null, null)) throw windowsError("replace", target);
}
