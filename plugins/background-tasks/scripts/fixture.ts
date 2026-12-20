// The app scripts/smoke.ts registers tasks for, as a command line tool: `<app> register <json>`,
// `<app> list`, `<app> unregister <id>`, `<app> key`, `<app> lock <log> <answer>` (takes a task's
// lock 20 times, writing enter and exit to the log). Each writes its answer to result.json beside
// the app (an executable or a script), lock to its own file `<answer>` (several run at once), and
// the "mark" handler appends each run to runs.jsonl there: the scheduler launches the app with its
// own environment, not the smoke's.
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { defineBackgroundTask, desktopAppKey, desktopLaunch, handleBackgroundLaunch, listBackgroundTasks, registerBackgroundTask, unregisterBackgroundTask } from "../src/index";
import * as linux from "../src/linux";
import { withLock } from "../src/lock";
import * as windows from "../src/windows";

const { directory, entry } = desktopLaunch();

defineBackgroundTask("mark", run => {
  writeFileSync(join(directory, "runs.jsonl"), `${JSON.stringify({ id: run.id, attempt: run.attempt, pid: process.pid, budgetMs: run.deadline - Date.now(), argv: process.argv })}\n`, { flag: "a" });
  return run.id.startsWith("retry") && run.attempt === 1 ? "retry" : "success";
});

if (!handleBackgroundLaunch()) {
  const at = process.argv.findIndex(item => ["register", "list", "unregister", "key", "lock"].includes(item));
  const [command, argument, answerFile] = process.argv.slice(at);
  const answer = async (): Promise<unknown> => {
    switch (command) {
      case "register": return registerBackgroundTask(JSON.parse(argument!));
      case "list": return listBackgroundTasks();
      case "unregister": return unregisterBackgroundTask(argument!);
      case "key": return desktopAppKey(entry);
      case "lock":
        for (let time = 0; time < 20; time++) {
          await withLock(join(directory, "stress.lock"), process.platform === "win32" ? windows.owners : linux.owners, async () => {
            writeFileSync(argument!, `enter ${process.pid}\n`, { flag: "a" });
            await new Promise(resolve => setTimeout(resolve, 0));
            writeFileSync(argument!, `exit ${process.pid}\n`, { flag: "a" });
          });
        }
        return true;
      default: throw new Error(`fixture: unknown command ${command}`);
    }
  };
  const write = (value: object) => writeFileSync(command === "lock" ? answerFile! : join(directory, "result.json"), JSON.stringify(value));
  await answer().then(value => write({ ok: true, value }), (error: Error) => write({ ok: false, name: error.name, error: error.message }));
}
