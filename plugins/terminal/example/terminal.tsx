// A terminal window running the user's shell (or the program given on the command line).
// Build the native library first: `bun run --cwd plugins/terminal build:native`.
// Run: `bun packages/core/cli.ts run plugins/terminal/example/terminal.tsx [program args…]`.
import { Column, Row, Text, Window, createApp } from "@tarve/core";
import terminal, { Terminal, type TerminalSession } from "../src/index";

const [program, ...args] = process.argv.slice(2);
let session: TerminalSession | undefined;
let title = "Terminal";
let status = "";

function View() {
  return (
    <Window title={title} width={900} height={560}>
      <Column style={{ flex: 1, background: "#0c0c0c" }}>
        {session ? <Terminal session={session} autoFocus copyOnSelect style={{ flex: 1, margin: 4 }} /> : null}
        {status ? <Row style={{ padding: 6, background: "#202020" }}><Text style={{ color: "#cccccc" }}>{status}</Text></Row> : null}
      </Column>
    </Window>
  );
}

const app = createApp(View, { plugins: [terminal] });
session = await terminal.client(app).open(program ? { program, args } : {});
app.update();
session.on("title", next => { title = next ?? "Terminal"; app.update(); });
void session.exited.then(code => { status = `The program exited with code ${code}.`; app.update(); });
await app.closed;
