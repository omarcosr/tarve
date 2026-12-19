// The @tarve/ui-extra gallery: a toolbar that overflows into a menu as the window narrows, a split
// button, an editable title, a find bar over the document, a 100,000-tile grid view and a
// shortcut recorder. ui-extra.tsx runs it; scripts/smoke-runtime-parity.ts drives it on every runtime.
import { Card, Column, Icon, Row, Scroll, Switch, Text, View, Window, createRef, darkTheme, lightTheme, store, theme } from "@tarve/core";
import {
  EditableText, FindBar, GridView, ShortcutRecorder, SplitButton, Toolbar, createTextFindProvider,
  type FindBarHandle, type GridKey, type ShortcutEntry, type ToolbarItem,
} from "@tarve/ui-extra";

const c = theme.colors;

export interface Tile { id: number; hue: number }
export const TILES: Tile[] = Array.from({ length: 100_000 }, (_, index) => ({ id: index, hue: (index * 37) % 360 }));

export const state = store({
  dark: false,
  rtl: false,
  bold: false,
  italic: false,
  title: "Quarterly report",
  body: "The tiles below are the photos of the quarter. The grid holds a hundred thousand of them; "
    + "only the rows in view are drawn. Find the word photos, replace it, or select tiles with the "
    + "keyboard, the mouse or a drag. The toolbar keeps every action within reach as the window narrows.",
  /** Counts the body's changes: the find bar's `revision`. */
  bodyVersion: 0,
  findOpen: true,
  /** The bar was closed once: opening it again focuses it. */
  findReopened: false,
  selection: [] as GridKey[],
  recording: false,
  shortcuts: [
    { id: "save", label: "Save", keys: "Ctrl+S" },
    { id: "find", label: "Find", keys: "Ctrl+F" },
    { id: "print", label: "Print", keys: "Ctrl+P" },
  ] as ShortcutEntry[],
  log: "Ready",
});

export const find = createRef<FindBarHandle>();
const provider = createTextFindProvider({ text: () => state.body, setText: text => { state.body = text; state.bodyVersion++; } });

const say = (text: string) => { state.log = text; };

function toolbarItems(): ToolbarItem[] {
  return [
    { type: "group", key: "text", label: "Text style", items: [
      { type: "toggle", key: "bold", label: "Bold", icon: <Text weight={700}>B</Text>, shortcut: "Ctrl+B", pressed: state.bold, onPressedChange: on => { state.bold = on; } },
      { type: "toggle", key: "italic", label: "Italic", icon: <Text style={{ fontStyle: "italic" }}>I</Text>, shortcut: "Ctrl+I", pressed: state.italic, onPressedChange: on => { state.italic = on; } },
    ] },
    { type: "separator", key: "s1" },
    { type: "button", key: "undo", label: "Undo", showLabel: true, onClick: () => say("Undo") },
    { type: "button", key: "redo", label: "Redo", showLabel: true, onClick: () => say("Redo") },
    { type: "separator", key: "s2" },
    { type: "menu", key: "insert", label: "Insert", showLabel: true, onSelect: value => say(`Insert ${value}`), items: [
      { value: "image", label: "Image", icon: <Icon name="download" size={14} /> },
      { value: "table", label: "Table" },
      { type: "separator" },
      { value: "link", label: "Link", shortcut: "Ctrl+K" },
    ] },
    { type: "split", key: "share", label: "Share", showLabel: true, icon: <Icon name="mail" size={14} />, onClick: () => say("Share"), onSelect: value => say(`Share ${value}`), items: [
      { value: "email", label: "By email" },
      { value: "link", label: "Copy link" },
    ] },
    { type: "button", key: "settings", label: "Settings", icon: <Icon name="settings" size={16} />, onClick: () => say("Settings") },
  ];
}

function TileView({ tile, selected }: { tile: Tile; selected: boolean }) {
  return (
    <Column gap={4} padding={6} style={{ height: "100%" }}>
      <View style={{ flex: 1, radius: 6, background: `hsl(${tile.hue} 65% ${selected ? 45 : 62}%)` }} />
      <Text size={11} color={c.mutedForeground}>{`#${tile.id}`}</Text>
    </Column>
  );
}

export function App() {
  return (
    <Window title="ui-extra gallery" width={1100} height={760} minWidth={420} minHeight={480} theme={state.dark ? darkTheme : lightTheme}>
      <Column flex={1} gap={12} padding={16} style={{ textDirection: state.rtl ? "rtl" : "ltr", background: c.background }}>
        <Row gap={12}>
          <Toolbar id="toolbar" label="Document" items={toolbarItems()} style={{ flex: 1 }} />
          <Switch id="dark" label="Dark" checked={state.dark} onCheckedChange={on => { state.dark = on; }} />
          <Switch id="rtl" label="Right to left" checked={state.rtl} onCheckedChange={on => { state.rtl = on; }} />
        </Row>
        <Row gap={12}>
          <EditableText id="title" label="Title" value={state.title} size={20} validate={draft => draft.trim() ? undefined : "The title cannot be empty"}
            onValueChange={title => { state.title = title; say(`Renamed to ${title}`); }} />
          <View style={{ flex: 1 }} />
          <SplitButton id="export" label="Export" variant="default" onClick={() => say("Export PDF")} onSelect={value => say(`Export ${value}`)} items={[
            { value: "png", label: "As PNG" },
            { value: "csv", label: "As CSV" },
          ]} />
        </Row>
        <Row flex={1} gap={12} align="stretch" style={{ minHeight: 0 }}>
          <Column flex={1} gap={8} style={{ minWidth: 0 }}>
            {state.findOpen
              ? <FindBar id="find" ref={find} provider={provider} revision={state.bodyVersion} autoFocus={state.findReopened}
                  onClose={() => { state.findOpen = false; state.findReopened = true; }} />
              : <Text size={12} color={c.mutedForeground}>Ctrl+F finds in the document</Text>}
            <Scroll flex={1} padding={12} style={{ radius: theme.radius.md, borderWidth: 1, borderColor: c.border, background: c.card }}>
              <Text id="document" highlight={provider.highlight()} style={{ lineHeight: 1.5, userSelect: "text" }}>{state.body}</Text>
            </Scroll>
          </Column>
          <Column gap={8} style={{ width: 440 }}>
            <Text size={12} color={c.mutedForeground}>{`${state.selection.length} of ${TILES.length} tiles selected`}</Text>
            <GridView<Tile> id="tiles" label="Tiles" items={TILES} itemKey={tile => tile.id} itemLabel={tile => `Tile ${tile.id}`}
              itemWidth={96} itemHeight={96} gap={6} selectionMode="multiple" selectedKeys={state.selection}
              onSelectionChange={keys => { state.selection = keys; }} onItemActivate={tile => say(`Opened tile ${tile.id}`)}
              renderItem={(tile, item) => <TileView tile={tile} selected={item.selected} />}
              style={{ borderWidth: 1, borderColor: c.border, background: c.card }} />
          </Column>
        </Row>
        <Card>
          <Row gap={16} padding={12} style={{ wrap: true }}>
            {state.shortcuts.map(entry => (
              <Column key={entry.id} gap={4}>
                <Text size={12} weight={600}>{entry.label}</Text>
                <ShortcutRecorder id={`shortcut-${entry.id}`} label={entry.label} value={entry.keys || null} entryId={entry.id} shortcuts={state.shortcuts}
                  onRecordingChange={on => { state.recording = on; }}
                  onValueChange={value => { entry.keys = value ?? ""; say(`${entry.label}: ${value ?? "none"}`); }} />
              </Column>
            ))}
          </Row>
        </Card>
        <Text id="log" size={12} color={c.mutedForeground}>{state.log}</Text>
      </Column>
    </Window>
  );
}
