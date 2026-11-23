// Preloaded into every Bun scenario by scripts/test-runner.ts: an assertion that throws at the
// top level while a native window is open would otherwise leave the process running silently
// until the runner's timeout. Print the error and exit 1 so the scenario fails at once.
for (const event of ["uncaughtException", "unhandledRejection"] as const) {
  process.on(event, (error: unknown) => {
    console.error(`[test-runner] ${event}:`, error);
    process.exit(1);
  });
}
