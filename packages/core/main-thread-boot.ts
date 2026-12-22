// macOS: `tarve run|dev` preload this, and a built app's bundle runs it first (src/main-thread.ts).
import { runOnMainThread } from "./src/main-thread";

export { entryFinished } from "./src/main-thread";

await runOnMainThread();
