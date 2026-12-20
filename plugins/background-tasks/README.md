# @tarve/plugin-background-tasks

Run a Tarve app's handlers while the app is in the background or not running. The OS scheduler
launches the app with no window, the app runs the task's handler within a time budget, and the
handler answers `"success"` or `"retry"`.

| Platform | Scheduler | Constraints |
| --- | --- | --- |
| Android | JobScheduler jobs (persisted across reboots), run in a process of their own | network, charging, idle |
| Windows | A per-user Task Scheduler task per task, in `\Tarve\<app>.<user SID>\<id>` | network, charging (AC power), idle |
| Linux | A systemd user timer (realtime, persistent) and oneshot service per task, `~/.config/systemd/user/tarve-<app>-<id>.{timer,service}` | network, charging; idle is refused |
| macOS | — | every call throws `BackgroundTasksUnsupportedError` |

```sh
bun add @tarve/plugin-background-tasks
```

## Use

Define the handlers and call `handleBackgroundLaunch()` at the top of the app's entry, before
anything opens a window. When the scheduler launched the app for a task, it runs the handler and
ends the process; otherwise it returns `false` and the app starts as usual.

```tsx
import { createApp } from "@tarve/core";
import backgroundTasks, { defineBackgroundTask, handleBackgroundLaunch, registerBackgroundTask } from "@tarve/plugin-background-tasks";

defineBackgroundTask("sync", async ({ signal, attempt, deadline }) => {
  const response = await fetch("https://api.example.com/sync", { signal });
  return response.ok ? "success" : "retry";
});

if (!handleBackgroundLaunch()) {
  const app = createApp(App, { plugins: [backgroundTasks] });
  await registerBackgroundTask({ id: "sync", handler: "sync", intervalMs: 60 * 60_000, constraints: { network: true } });
}
```

The plugin is optional: the functions work on their own (also inside a handler, to reschedule),
and as a plugin the same calls are app commands, `backgroundTasks.client(app).register(…)`.
Importing it costs nothing until a function is called: no process, timer or native call.

## API

- `defineBackgroundTask(name, handler)`: names a handler (`[A-Za-z0-9_-]{1,64}`). A background
  launch runs the entry again, so every handler must be defined before `handleBackgroundLaunch()`.
- `handleBackgroundLaunch(argv = process.argv)`: `false` for the app's own launches; `true` when
  this launch runs a task (or removes the app's tasks for its uninstaller), then the process ends.
- `registerBackgroundTask(request)`: registers or replaces the task `request.id`, resolves with
  what is registered. Registering a periodic task with the handler, interval, constraints and
  budget it has changes nothing (its next run, its retries, a run under way), so an app can
  register its tasks at every start; registering a one-off task sets its due time from now.
  - one-off: `delayMs` (default 0), the earliest run;
  - periodic: `intervalMs`, at most one run per interval, the first within the first interval:
    at least 15 minutes on Android (JobScheduler's floor), 1 minute on Windows (in whole minutes)
    and Linux, and at most 31 days on Windows (Task Scheduler's longest repetition). Other
    intervals are refused, not stretched;
  - `constraints`: `{ network?, charging?, idle? }`;
  - `budgetMs`: how long a run may take, 1 000 to 600 000 (default 60 000; Android stops a job
    at 10 minutes).
- `unregisterBackgroundTask(id)`: `true` when it removed a task. A run under way finishes
  (on Android the system stops it when the app removes it: see Platforms).
- `listBackgroundTasks()`: the registered tasks: `{ id, handler, runAt | intervalMs, constraints, budgetMs, retries }`.

The handler gets `{ id, handler, attempt, signal, deadline }`. Returning nothing or `"success"`
ends the run; `"retry"` runs it again after a backoff of 30 s doubling up to 5 hours (attempt
counts up); a throw is a failure, logged, with no retry (a one-off task is then removed, a
periodic one runs at its next interval). When the budget runs out, `signal` aborts and the run
ends as a retry without waiting for the handler. A one-off task is removed after a run that
does not ask for a retry. A run counts as an attempt from its start: one the OS ends or that
crashes comes again as a retry, after its budget, a minute and the backoff. A registration (or
removal) of the task made while it runs, by the app or by the handler itself (to reschedule a
one-off task), stays: the run's end leaves it as it is. Errors name what is wrong: a malformed
request is a `TypeError`, an unsupported platform or constraint a `BackgroundTasksUnsupportedError`.

## Platforms

**Android.** The plugin's package.json adds its Java (`tarve.android.java`), a `JobService` in a
process of its own (`:tarve_background`), `RECEIVE_BOOT_COMPLETED` (jobs survive a reboot) and
`ACCESS_NETWORK_STATE` (JobScheduler requires it for a network constraint) to the APK. A run is `dev.tarve.TarveHeadless`: the app's bundle on QuickJS-ng with no activity or
window, in the job's process, which ends after the run; a job that comes while another runs
waits for a fresh process. JobScheduler keeps the schedule, the constraints and the backoff;
an idle job takes no backoff (the system runs it again in a later idle window). When the system
stops a run (its constraints no longer hold, its time is up, or the app changed or removed the
task from its own process) the run's `signal` aborts, the run ends as a retry, and its process
ends 5 seconds later if the handler still holds it; a handler that keeps the JavaScript busy
past its budget is ended 5 seconds after it the same way. A handler that registers or removes
its own task has it done once its run has ended. Apps built with
`--runtime bun` for Android cannot run handlers. WorkManager is the AndroidX library over the
same JobScheduler (Tarve's minimum is API 26): the APK has no AndroidX, so the plugin uses
JobScheduler directly. Force a run: `adb shell cmd jobscheduler run -f <package> <job id>`.

**Windows.** A Task Scheduler task per task, in a folder of the app for the user (two users of
one machine each have theirs), registered with `%SystemRoot%\System32\schtasks.exe` from a
task definition that gives the user full access to it (so its run can reschedule or remove it
even when an elevated process registered it): it runs only while the user is signed in, at the
least privilege, launching the app's executable (or the runtime and the script) with
`--tarve-background-task=…`. Built Tarve executables are GUI-subsystem programs: no console
opens; a script run by `bun.exe` or `node.exe` shows one. A one-off trigger repeats every 15
minutes until its run removes it, so a run held back by its conditions comes later. This works
for any app, packaged or not; MSIX packages could use the system's packaged background tasks
(`IBackgroundTask` with an app-service host) instead, which need package identity, a declared
entry point and a WinRT host process, and run under the app's package lifetime rules rather
than as the user's ordinary process. Uninstalling: add the remove flag to the setup's hooks in
the app's package.json; it removes the app's tasks and its `\Tarve\<app>.<user SID>` folder (and `\Tarve`
once no app has one). While the app is installed, its last task going leaves the empty folder.

```json
{ "tarve": { "installer": { "hooks": { "beforeUninstall": [["--tarve-background-tasks-remove-all"]] } } } }
```

**Linux.** A systemd user timer starts a oneshot service that launches the app. Without a user
manager (`systemctl --user` cannot connect: a container, a session without logind) every call
throws `BackgroundTasksUnsupportedError`. The timer is a realtime one (`OnCalendar=` at the next
run, in UTC) with `Persistent=true`: a run due while the machine was off or asleep, or while the
user was signed out, comes as soon as the user manager runs again, as Windows'
`StartWhenAvailable` does. Each run registers the next one (a periodic task an interval later).
A periodic task's timer also repeats by itself (`OnActiveSec=` and `OnUnitActiveSec=` of the
interval, counted while the machine is up), so a launch that fails (the app moved, its directory
gone) does not end it. Registering the same periodic task again leaves it as it is only while its
timer waits to elapse (systemd's next elapse by either clock, read with `systemctl show --value`,
which systemd before 251 answers too); one that does not (stopped by hand, or past its last
elapse) is registered again. Registering a periodic task with another interval can run it at once:
`OnUnitActiveSec=` counts from the service's last start, so a new interval already past since then
elapses as the timer starts. The runner checks network (a default route) and AC power before the handler; a run they hold
back comes 15 minutes later (a periodic one at most an interval later). Package uninstalls run
no app hook: the service has `ConditionPathExists` on the executable and on the script, so a
removed app's timer starts nothing; `--tarve-background-tasks-remove-all` removes the units.

**App identity.** On Windows and Linux an app's tasks are keyed by its entry (its executable,
its script, or the entry `tarve run` runs): its name and a hash of its path, so a launch by the
scheduler, the app itself and its uninstaller agree whatever `appIdentity` `createApp` gets; a
build at another path has tasks of its own. Under `tarve run` and `tarve dev` the scheduler
launches `tarve run` of the same entry and flags (the same CLI, on the same runtime: on Node.js
`--node=` the Node.js that run used, so the scheduler's PATH need not have it) from the
project's directory, the task's run after `--` (`tarve run` passes what follows `--` to the app),
which works after the dev run has ended (on Node.js that run's bundle is a temporary file). The
CLI gives that command in `TARVE_RUN_COMMAND`, which the plugin takes out of the environment as it
loads, so the processes the app starts do not take it for theirs.

**One writer at a time.** The app's process and the runs the scheduler starts read, check and
write a task's registration under the task's lock: on Windows and Linux a lock file, in
`%LOCALAPPDATA%\Tarve\background-tasks` and beside the units, that only one process can create
(`O_EXCL`), holding its owner (pid and what tells it from a later process of that pid), flushed to
disk; on Android a file lock in the app's no-backup files. A lock whose owner has ended, or one
still empty or unreadable 10 s after it was made (its process ended making it), is broken: renamed
aside and deleted, by one process at a time. A process waits at most 30 s for a lock, every retry
included, then fails with an error naming the holder, or the folder when no lock file can be made
there (a folder that denies creating files). A process stalled more than 10 s between creating
the lock file and writing its owner, or while breaking a lock, can lose the lock to another. On Windows a lock's owner is its pid and its program's name: when
a process of the same program gets that pid after its owner ended, the lock is kept until a waiting
process times out. A registration or removal the app makes while a run ends stays as the app made it.

## Tests

```sh
bun test plugins/background-tasks                   # unit tests
bun run smoke:background-tasks                      # Windows or Linux: real tasks on Bun, Node.js, txiki.js and under tarve run
bun run smoke:background-tasks:android              # an emulator or device on adb
```

`example/app.tsx` registers an hourly sync that needs a network, or one in a minute.
