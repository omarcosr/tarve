// The @tarve/ui-extra gallery. Ctrl+F opens the find bar, F3 and Shift+F3 step through matches;
// the shortcut recorders hear keys through keyboardEvents.
import { createApp } from "@tarve/core";
import { attachShortcutRecorders } from "@tarve/ui-extra";
import { App, find, state } from "./ui-extra-view";

const app = createApp(App, { keyboardEvents: true });
attachShortcutRecorders(app);
// While a recorder records, a press is the new shortcut, not a command.
const hotkey = (keys: string, run: () => void) => app.registerHotkey(keys, () => { if (!state.recording) run(); });
// An open find bar takes focus; a closed one opens focused.
hotkey("Ctrl+F", () => {
  if (state.findOpen) find.current?.focus();
  else state.findOpen = true;
});
hotkey("F3", () => find.current?.next());
hotkey("Shift+F3", () => find.current?.previous());
await app.ready;
await app.closed;
