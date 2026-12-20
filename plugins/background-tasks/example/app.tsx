// Background tasks example: a "sync" handler that records when it ran, registered as an hourly
// task that needs a network, or once in a minute. Close the app: the OS still runs it.
//   bun ../../../packages/core/cli.ts run app.tsx                       (Windows, Linux)
//   bun ../../../packages/core/cli.ts build app.tsx --target android-arm64 --outfile Sync.apk
import { appConfigDirectory, Button, Column, createApp, Row, store, Text, Window } from "@tarve/core";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import backgroundTasks, { defineBackgroundTask, handleBackgroundLaunch, type BackgroundTask } from "../src/index";

const record = join(appConfigDirectory(), "last-sync.txt");

// First, before anything opens a window: a background launch runs this and ends.
defineBackgroundTask("sync", async ({ signal, attempt }) => {
  const response = await fetch("https://example.com/", { signal }).catch(() => undefined);
  if (!response?.ok) return attempt < 5 ? "retry" : "success";
  mkdirSync(appConfigDirectory(), { recursive: true });
  writeFileSync(record, new Date().toISOString());
  return "success";
});

if (!handleBackgroundLaunch()) {
  const state = store({ tasks: [] as BackgroundTask[], last: "never", error: "" });
  const app = createApp(() => (
    <Window title="Background tasks" width={480} height={320}>
      <Column style={{ padding: 20, gap: 12 }}>
        <Text>{`Last background sync: ${state.last}`}</Text>
        <Row style={{ gap: 8 }}>
          <Button onClick={() => void act(() => tasks.register({ id: "hourly", handler: "sync", intervalMs: 3_600_000, constraints: { network: true } }))}>Sync hourly</Button>
          <Button variant="secondary" onClick={() => void act(() => tasks.register({ id: "soon", handler: "sync", delayMs: 60_000 }))}>Sync in a minute</Button>
          <Button variant="secondary" onClick={() => void act(async () => { for (const task of state.tasks) await tasks.unregister(task.id); })}>Remove all</Button>
        </Row>
        {state.tasks.map(task => <Text key={task.id}>{`${task.id}: ${task.intervalMs ? `every ${task.intervalMs / 60_000} min` : `once at ${new Date(task.runAt!).toLocaleTimeString()}`}${task.retries ? `, ${task.retries} retries` : ""}`}</Text>)}
        {state.error ? <Text style={{ color: "#c33" }}>{state.error}</Text> : null}
      </Column>
    </Window>
  ), { plugins: [backgroundTasks] });
  const tasks = backgroundTasks.client(app);

  async function act(change: () => Promise<unknown>): Promise<void> {
    try {
      await change();
      state.error = "";
    } catch (error) {
      state.error = (error as Error).message;
    }
    state.tasks = await tasks.list().catch(() => []);
    try { state.last = readFileSync(record, "utf8"); } catch { state.last = "never"; }
  }

  await app.ready;
  await act(async () => {});
}
