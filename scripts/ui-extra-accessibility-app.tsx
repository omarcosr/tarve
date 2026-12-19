// The app scripts/smoke-ui-extra-accessibility.ps1 reads through UI Automation: a @tarve/ui-extra
// Toolbar and a GridView of 100,000 items.
import { Column, Text, Window, createApp, store } from "@tarve/core";
import { GridView, Toolbar } from "@tarve/ui-extra";

const state = store({ last: "Nothing yet" });
const photos = Array.from({ length: 100_000 }, (_, index) => index);

function App() {
  return (
    <Window title="Tarve UI Extra Accessibility Smoke" width={720} height={560}>
      <Column flex={1} gap={12} padding={16}>
        <Toolbar id="tb" label="Formatting" items={[
          { type: "group", key: "style", label: "Text style", items: [
            { type: "toggle", key: "bold", label: "Bold", shortcut: "Ctrl+B" },
            { type: "toggle", key: "italic", label: "Italic" },
          ] },
          { type: "separator", key: "s1" },
          { type: "button", key: "undo", label: "Undo", onClick: () => { state.last = "Undo pressed"; } },
          { type: "menu", key: "insert", label: "Insert", onSelect: value => { state.last = `Inserted ${value}`; }, items: [
            { value: "image", label: "Image" },
            { value: "table", label: "Table" },
          ] },
          { type: "split", key: "save", label: "Save", showLabel: true, onClick: () => { state.last = "Saved"; }, items: [{ value: "as", label: "Save as" }] },
        ]} />
        <Text id="last">{state.last}</Text>
        <GridView id="photos" label="Photos" items={photos} itemLabel={index => `Photo ${index}`} itemWidth={120} itemHeight={72} gap={6}
          selectionMode="multiple" defaultSelectedKeys={[1]} onItemActivate={index => { state.last = `Opened Photo ${index}`; }}
          renderItem={index => <Text size={12}>{`#${index}`}</Text>} />
      </Column>
    </Window>
  );
}

const app = createApp(App);
await app.ready;
await app.closed;
