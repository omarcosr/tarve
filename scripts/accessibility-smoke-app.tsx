/** @jsxImportSource ../packages/core/src */
import {
  Button,
  Column,
  DataGrid,
  Field,
  Input,
  Modal,
  NavigationMenu,
  Scroll,
  Select,
  Text,
  TextArea,
  View,
  Window,
  createApp,
  layoutText,
  type TextLayoutStyle,
} from "../packages/core/src/index";

let email = "initial@example.com";
let password = "topsecret";
let notes = "First line\nabc אבג";
let selectOpen = true;
let selectValue = "alpha";
let navigationValue = "overview";
let gridSelection: Array<string | number> = ["alpha"];
let dialogOpen = false;
let dialogValue = "dialog value";
let barPresses = 0;
let heldBarFocused = false;
let menuOpen = false;

// An editor the app draws: two lines of a 900-unit document starting at 300, its selection in
// the document's offsets, each line drawn from a text layout.
const editorStyle: TextLayoutStyle = { fontSize: 14, lineHeight: 1.5, fontFamily: "sans-serif", whiteSpace: "pre" };
const editorLines = ["line 41", "line 42 text"];
const editorLayouts = editorLines.map(line => layoutText(line, { style: editorStyle }));
let editorSelection = { anchor: 308, focus: 315 };

const gridRows = [
  { id: "alpha", name: "Alpha row" },
  { id: "beta", name: "Beta row" },
];

function App() {
  return (
    <Window title="Tarve Accessibility Smoke" width={760} height={930} minWidth={640} minHeight={560} position="center">
      <Column padding={24} gap={16} style={{ width: "100%", height: "100%" }}>
        <Text size={24} weight={700}>Accessibility smoke</Text>

        <Field id="a11y-email-field" label="Email address" error="Email validation message" required>
          <Input id="a11y-email" type="email" value={email} onChange={(value) => { email = value; }} />
        </Field>

        <Field id="a11y-password-field" label="Password" description="Password must stay private." required>
          <Input id="a11y-password" type="password" value={password} onChange={(value) => { password = value; }} />
        </Field>

        <Field id="a11y-notes-field" label="Notes" description="Multiline bidirectional text." required>
          <TextArea id="a11y-notes" value={notes} onChange={(value) => { notes = value; }} style={{ height: 110 }} />
        </Field>

        <View id="a11y-editor" aria-label="Smoke editor" style={{ height: 50, shrink: 0, background: "#20232a" }}
          textClient={{ caret: { x: 4, y: 25, width: 1, height: 21 }, multiline: true, value: editorLines.join("\n"), valueOffset: 300, documentLength: 900,
            selection: editorSelection, lines: editorLayouts.map((layout, index) => ({ layout, x: 4, y: 4 + index * 21 })) }}
          onTextCommand={(event) => { if (event.command === "setSelection" && event.selection) editorSelection = event.selection; }}>
          {editorLines.map((line, index) => (
            <Text key={index} color="#d4d4d4" style={{ ...editorStyle, position: "absolute", left: 4, top: 4 + index * 21 }}>{line}</Text>
          ))}
        </View>

        <Button id="a11y-open-dialog" onClick={() => { dialogOpen = true; }}>
          Open accessibility dialog
        </Button>

        <View id="a11y-landmark" role="navigation" aria-label="Smoke landmarks" style={{ direction: "row", gap: 12, align: "center" }}>
          <Button id="a11y-announce" aria-posinset="1" aria-setsize="3" onClick={() => app.announce("Smoke announcement")}>Announce</Button>
          <Button id="a11y-announce-twice" onClick={() => { app.announce("Alpha"); setTimeout(() => app.announce("Beta")); }}>Announce twice</Button>
          <Button id="a11y-more" aria-expanded={menuOpen} aria-controls="a11y-menu" onClick={() => { menuOpen = !menuOpen; }}>Smoke more</Button>
          {menuOpen && <View id="a11y-menu" role="menu" aria-label="Smoke menu"><Text>Smoke item</Text></View>}
          <canvas id="a11y-chart" width={120} height={40} role="figure" aria-label="Smoke chart"
            aria={{ nodes: [
              { id: "bar", role: "button", label: "Smoke bar", x: 0, y: 0, width: 40, height: 40, actions: ["click"] },
              { id: "held", role: "button", label: heldBarFocused ? "Smoke held bar focused" : "Smoke held bar", disabled: true,
                x: 50, y: 0, width: 40, height: 40, actions: ["focus", "click"] },
            ] }}
            onAccessibleAction={(event) => {
              if (event.node === "bar" && event.action === "click") barPresses++;
              if (event.node === "held" && event.action === "focus") heldBarFocused = true;
            }}
            onDraw={(context) => { context.fillStyle = "#4a7"; context.fillRect(0, 0, 40, 40); }} />
          <View id="a11y-status" role="status" aria-label={`Bar status ${barPresses}`}>
            <Text>{barPresses ? `Bar activated ${barPresses}` : "Bar idle"}</Text>
          </View>
        </View>

        <NavigationMenu
          id="a11y-navigation"
          value={navigationValue}
          items={[
            { value: "overview", label: "Overview nav" },
            { value: "settings", label: "Settings nav" },
          ]}
          onValueChange={(value) => { navigationValue = value; }}
        />

        <Select
          id="a11y-select"
          open={selectOpen}
          value={selectValue}
          options={[
            { value: "alpha", label: "Alpha option" },
            { value: "beta", label: "Beta option" },
          ]}
          onOpenChange={(open) => { selectOpen = open; }}
          onValueChange={(value) => { selectValue = value; }}
        />

        <DataGrid
          id="a11y-grid"
          columns={[{ key: "name", header: "Name" }]}
          rows={gridRows}
          rowKey={(row) => row.id}
          height={110}
          rowHeight={34}
          selectionMode="single"
          selectedKeys={gridSelection}
          onSelectionChange={(keys) => { gridSelection = keys; }}
        />

        <Scroll id="a11y-scroll" style={{ width: "100%", height: 110 }}>
          <Column gap={8} style={{ width: "100%" }}>
            <Text>Scrollable accessibility region</Text>
            <View style={{ direction: "row", gap: 12, align: "center" }}>
              <Button id="a11y-held" aria-disabled>Held action</Button>
              <View id="a11y-tab" role="tab" aria-label="Smoke tab" aria-posinset="2" aria-setsize="5">
                <Button id="a11y-tab-close">Close tab</Button>
              </View>
            </View>
            <View style={{ height: 260 }} />
            <Button id="a11y-scroll-target">Bring me into view</Button>
          </Column>
        </Scroll>
      </Column>

      <Modal
        id="a11y-dialog"
        open={dialogOpen}
        title="Accessibility dialog"
        description="Modal UIA scope"
        showClose={false}
        onOpenChange={(open) => { dialogOpen = open; }}
      >
        <Column gap={12}>
          <Field id="a11y-dialog-field" label="Dialog value" description="Editable inside the modal.">
            <Input id="a11y-dialog-input" value={dialogValue} onChange={(value) => { dialogValue = value; }} />
          </Field>
          <Button id="a11y-dialog-close" onClick={() => { dialogOpen = false; }}>Close dialog</Button>
        </Column>
      </Modal>
    </Window>
  );
}

const app = createApp(App);
await app.closed;
