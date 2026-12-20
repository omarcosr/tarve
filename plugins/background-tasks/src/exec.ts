import { spawn } from "node:child_process";

export interface Execution {
  ok: boolean;
  /** stdout then stderr, or why it did not start. */
  output: string;
}

/** Runs `command` without blocking the app's thread: whether it exited 0, and what it wrote. */
export function exec(command: string, args: readonly string[]): Promise<Execution> {
  return new Promise(resolve => {
    let stdout = "";
    let stderr = "";
    let status: number | null = null;
    // Its exit and the end of both pipes, in whichever order the runtime reports them.
    let pending = 3;
    const done = () => {
      if (--pending === 0) resolve({ ok: status === 0, output: `${stdout}${stderr}` });
    };
    const child = spawn(command, args, { windowsHide: true });
    child.on("error", error => resolve({ ok: false, output: `${command}: ${(error as Error).message}` }));
    const { stdout: out, stderr: err } = child;
    // No pipes: it did not start, and its "error" answers.
    if (!out || !err) return;
    out.setEncoding("utf8");
    err.setEncoding("utf8");
    out.on("data", (chunk: string) => { stdout += chunk; });
    err.on("data", (chunk: string) => { stderr += chunk; });
    out.on("end", done);
    err.on("end", done);
    child.on("exit", code => {
      status = code;
      done();
    });
  });
}
