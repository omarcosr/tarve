// A small editor drawn by the app, on the text client and text layout APIs alone: typing, the
// IME's composition in place, editing keys, the clipboard, mouse selection, right-to-left text,
// and a 100,000-line document with only its visible lines laid out.
// `bun editor-minimal/editor-minimal.tsx 1000000` opens a million lines.
import { createApp } from "@tarve/core";
import { Editor } from "./editor";
import { App, sampleDocument } from "./editor-minimal-view";

const editor = new Editor(sampleDocument(Number(process.argv[2] ?? 100_000)));
const app = createApp(() => <App editor={editor} />);
await app.ready;
app.focus("editor");
await app.closed;
