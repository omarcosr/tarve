// The @tarve/ui-extra gallery, on two pages with the theme and the text direction switchable.
// Commands: a toolbar that overflows into a menu as the window narrows, a split button, an
// editable title, a find bar over the document, a 100,000-tile grid view and a shortcut recorder.
// Inputs: every input widget, controlled, with the locale switchable. ui-extra.tsx runs it;
// scripts/smoke-runtime-parity.ts drives the commands page on every runtime.
import { Card, Column, Icon, Row, Scroll, Select, Switch, Tabs, Text, View, Window, createRef, darkTheme, lightTheme, store, theme, type Child } from "@tarve/core";
import {
  Autocomplete, ColorPicker, DateRangePicker, EditableText, FindBar, GridView, NumberInput, RangeSlider, ShortcutRecorder, SplitButton,
  Stepper, TimeInput, TokenField, Toolbar, createTextFindProvider,
  type AutocompleteOption, type DateRange, type FindBarHandle, type GridKey, type RangeValue, type ShortcutEntry, type ToolbarItem,
} from "@tarve/ui-extra";

const c = theme.colors;
const countries: AutocompleteOption[] = [
  "Argentina", "Australia", "Austria", "Belgium", "Brazil", "Canada", "Chile", "Denmark", "Finland", "France", "Germany",
  "India", "Ireland", "Israel", "Italy", "Japan", "Mexico", "Netherlands", "Norway", "Portugal", "Spain", "Sweden",
].map(name => ({ value: name.toLowerCase(), label: name }));

/** The inputs page's values. */
const inputs = {
  locale: "en-US",
  price: [120, 640] as RangeValue,
  amount: 1250.5 as number | null,
  guests: 2,
  tags: ["design", "tarve"],
  country: "",
  city: "",
  color: "#3b82f6",
  stay: { start: "2026-07-06", end: "2026-07-10" } as DateRange | null,
  time: "09:30",
};

/** Suggestions from a slow source: what an `Autocomplete` with `loadOptions` waits for. */
function searchCities(query: string, signal: AbortSignal): Promise<AutocompleteOption[]> {
  const cities = ["Amsterdam", "Berlin", "Lisbon", "London", "Madrid", "Paris", "Porto", "Rome", "São Paulo", "Tokyo", "Vienna"];
  return new Promise(resolve => {
    const timer = setTimeout(() => resolve(cities.filter(city => city.toLowerCase().includes(query.trim().toLowerCase()))
      .map(city => ({ value: city, label: city, description: "City" }))), 250);
    signal.addEventListener("abort", () => clearTimeout(timer));
  });
}

function Section({ title, value, children }: { title: string; value: string; children: Child }) {
  return (
    <Card title={title} style={{ width: 340, shrink: 0, gap: 12 }}>
      {children}
      <Text size={12} color={c.mutedForeground}>{value}</Text>
    </Card>
  );
}

export interface Tile { id: number; hue: number }
export const TILES: Tile[] = Array.from({ length: 100_000 }, (_, index) => ({ id: index, hue: (index * 37) % 360 }));

export const state = store({
  page: "commands" as "commands" | "inputs",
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

function CommandsPage() {
  return (
    <Column flex={1} gap={12} style={{ minHeight: 0 }}>
      <Row gap={12}>
        <Toolbar id="toolbar" label="Document" items={toolbarItems()} style={{ flex: 1 }} />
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
  );
}

function InputsPage() {
  const money = (value: number) => new Intl.NumberFormat(inputs.locale, { style: "currency", currency: "EUR", maximumFractionDigits: 0 }).format(value);
  return (
    <Scroll flex={1}>
      <Column gap={16} style={{ width: "100%" }}>
        <Select id="locale" value={inputs.locale} style={{ width: 160 }} options={[
          { value: "en-US", label: "English (US)" }, { value: "de-DE", label: "Deutsch" }, { value: "pt-BR", label: "Português (BR)" },
          { value: "he-IL", label: "עברית" }, { value: "ja-JP", label: "日本語" },
        ]} onValueChange={next => { inputs.locale = next; }} />
        <Row gap={16} style={{ wrap: true, align: "start" }}>
          <Section title="Range slider" value={`${money(inputs.price[0])} – ${money(inputs.price[1])}`}>
            <RangeSlider id="price" label="Price" value={inputs.price} min={0} max={1000} step={10} minDistance={50}
              formatValue={money} onValueChange={next => { inputs.price = next; }} style={{ width: "100%" }} />
          </Section>
          <Section title="Number input and stepper" value={`${inputs.amount ?? "empty"} · ${inputs.guests} guests`}>
            <NumberInput id="amount" label="Amount" value={inputs.amount} min={0} step={0.5} precision={2} locale={inputs.locale}
              onValueChange={next => { inputs.amount = next; }} />
            <Stepper id="guests" label="Guests" value={inputs.guests} min={1} max={12}
              formatValue={n => `${n} ${n === 1 ? "guest" : "guests"}`} onValueChange={next => { inputs.guests = next; }} />
          </Section>
          <Section title="Token field" value={inputs.tags.join(", ") || "no tags"}>
            <TokenField id="tags" label="Tags" placeholder="Add tags…" value={inputs.tags} onValueChange={next => { inputs.tags = next; }}
              validate={tag => /^[\p{L}\d-]+$/u.test(tag) || `${tag}: letters, digits and dashes only`} style={{ width: "100%" }} />
          </Section>
          <Section title="Autocomplete" value={`${inputs.country || "—"} · ${inputs.city || "—"}`}>
            <Autocomplete id="country" label="Country" placeholder="Country" options={countries} value={inputs.country}
              onValueChange={next => { inputs.country = next; }} style={{ width: "100%" }} />
            <Autocomplete id="city" label="City" placeholder="City (loaded as you type)" loadOptions={searchCities} value={inputs.city}
              onValueChange={next => { inputs.city = next; }} style={{ width: "100%" }} />
          </Section>
          <Section title="Colour picker" value={inputs.color}>
            <ColorPicker id="color" label="Accent colour" value={inputs.color} onValueChange={next => { inputs.color = next; }}
              style={{ width: "100%", padding: 0, borderWidth: 0 }} />
          </Section>
          <Section title="Date range and time" value={`${inputs.stay ? `${inputs.stay.start} → ${inputs.stay.end}` : "no dates"} · ${inputs.time || "no time"}`}>
            <DateRangePicker id="stay" label="Stay" locale={inputs.locale} value={inputs.stay} onValueChange={next => { inputs.stay = next; }}
              style={{ width: "100%" }} />
            <TimeInput id="time" label="Check-in time" locale={inputs.locale} value={inputs.time} onValueChange={next => { inputs.time = next; }} />
          </Section>
        </Row>
      </Column>
    </Scroll>
  );
}

export function App() {
  return (
    <Window title="Tarve — UI extra" width={1120} height={860} minWidth={420} minHeight={480} theme={state.dark ? darkTheme : lightTheme}>
      <Column flex={1} gap={12} padding={16} style={{ textDirection: state.rtl ? "rtl" : "ltr", background: c.background }}>
        <Row gap={12} style={{ wrap: true, align: "center" }}>
          <Text size={24} weight={650}>UI extra</Text>
          <View style={{ flex: 1 }} />
          <Switch id="dark" label="Dark" checked={state.dark} onCheckedChange={on => { state.dark = on; }} />
          <Switch id="rtl" label="Right to left" checked={state.rtl} onCheckedChange={on => { state.rtl = on; }} />
        </Row>
        <Tabs id="page" value={state.page} onValueChange={page => { state.page = page === "inputs" ? "inputs" : "commands"; }}
          style={{ flex: 1, minHeight: 0 }} items={[
            { value: "commands", label: "Commands", content: <CommandsPage /> },
            { value: "inputs", label: "Inputs", content: <InputsPage /> },
          ]} />
      </Column>
    </Window>
  );
}
