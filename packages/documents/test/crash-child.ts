// A run that edits a document, waits for its autosave and is killed (no exit handlers, no
// cleanup); with --recover, the next run printing what it can recover.
import { createDocuments } from "../src/index";
import { text } from "./helpers";

const [state, mode] = process.argv.slice(2);
const docs = createDocuments({ ...text, directory: state!, recent: false, autosave: { delay: 20 }, onAutosave: () => {
  console.log("autosaved");
  process.kill(process.pid, "SIGKILL");
} });
if (mode === "--recover") {
  console.log(JSON.stringify((await docs.recoverable()).map(item => ({ title: item.title, content: item.content }))));
} else {
  docs.create().edit("typed before the crash");
}
