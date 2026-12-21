import { describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { nativePath } from "./bridge/runtime";
import { lockFile } from "./file-lock";

const hasNative = (() => { try { return existsSync(nativePath()); } catch { return false; } })();

function folder(): { path: string; remove(): void } {
  const path = mkdtempSync(join(tmpdir(), "tarve-file-lock-"));
  return { path, remove: () => rmSync(path, { recursive: true, force: true }) };
}

/** Settles once the child wrote `text`; throws when it ended first. */
async function written(stream: ReadableStream<Uint8Array>, text: string): Promise<void> {
  const decoder = new TextDecoder();
  let seen = "";
  for await (const chunk of stream) {
    seen += decoder.decode(chunk, { stream: true });
    if (seen.includes(text)) return;
  }
  throw new Error(`the child ended without writing "${text}": ${seen}`);
}

describe.skipIf(!hasNative)("lockFile", () => {
  test("a held file is not locked again, also by this process, until let go; remove deletes it while held", () => {
    const dir = folder();
    try {
      const path = join(dir.path, "app.lock");
      const first = lockFile(path);
      expect(first?.path).toBe(path);
      expect(existsSync(path)).toBe(true);
      expect(lockFile(path)).toBeUndefined();
      first!.release();
      first!.release();
      expect(existsSync(path)).toBe(true);
      const second = lockFile(path);
      expect(second).toBeDefined();
      second!.remove();
      expect(existsSync(path)).toBe(false);
      lockFile(path)!.release();
    } finally {
      dir.remove();
    }
  });

  test("a file that cannot be opened throws Node's error", () => {
    const dir = folder();
    try {
      const path = join(dir.path, "missing", "app.lock");
      let error: unknown;
      try {
        lockFile(path);
      } catch (thrown) {
        error = thrown;
      }
      expect(error).toMatchObject({ code: "ENOENT", path });
    } finally {
      dir.remove();
    }
  });

  test("a process killed while holding a lock lets it go", async () => {
    const dir = folder();
    try {
      const path = join(dir.path, "app.lock");
      const script = `const { lockFile } = await import(${JSON.stringify(join(import.meta.dir, "file-lock.ts"))});
if (!lockFile(${JSON.stringify(path)})) process.exit(2);
console.log("locked");
setInterval(() => {}, 1 << 30);`;
      const child = Bun.spawn([process.execPath, "-e", script], { stdout: "pipe", stderr: "inherit", timeout: 30_000, killSignal: "SIGKILL" });
      try {
        await written(child.stdout, "locked");
        expect(lockFile(path)).toBeUndefined();
      } finally {
        child.kill("SIGKILL");
        await child.exited;
      }
      const after = lockFile(path);
      expect(after).toBeDefined();
      after!.release();
    } finally {
      dir.remove();
    }
  });
});
