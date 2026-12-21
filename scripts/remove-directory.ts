import { rm } from "node:fs/promises";

/**
 * Removes a directory an executable just ran from. On GitHub's Windows runners a file in it can
 * still be open without delete sharing (EBUSY) a moment after the executable's exit is reported
 * (1 ms and 85 ms after), and Bun's rm ignores maxRetries: tries again on EBUSY alone, for up
 * to 10 s.
 */
export async function removeDirectory(path: string): Promise<void> {
  for (let attempt = 1; ; attempt++) {
    try {
      return await rm(path, { recursive: true, force: true });
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "EBUSY" || attempt === 50) throw error;
      await Bun.sleep(200);
    }
  }
}
