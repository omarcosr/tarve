# @tarve/ui-extra

Extra widgets for [Tarve](https://github.com/omarcosr/tarve) apps that the core leaves out, built only on `@tarve/core`'s public components. Nothing here loads unless an app imports it.

- [Inputs](#inputs): a two-thumb range slider, a number input and a stepper, a token field, an
  autocomplete, a colour picker, a date range picker and a time input.
- [Commands](#commands): a toolbar, a split button, editable text, a grid view, a find bar and a
  shortcut recorder.

```sh
bun add @tarve/ui-extra
```

## Inputs

```tsx
import { Window, createApp } from "@tarve/core";
import { RangeSlider, TokenField } from "@tarve/ui-extra";

let price: [number, number] = [20, 80];
let tags = ["tarve"];

createApp(() => (
  <Window title="Filters">
    <RangeSlider id="price" label="Price" value={price} step={5} onValueChange={next => { price = next; }} />
    <TokenField id="tags" label="Tags" value={tags} onValueChange={next => { tags = next; }} />
  </Window>
));
```

Every widget:

- is **controlled** (`value` with `onValueChange`) or **uncontrolled** (`defaultValue`, the widget
  keeps its own state);
- takes an `id`, which names its parts (`${id}-start`, `${id}-input`, `${id}-option-0`…) for
  tests, focus and ARIA relations;
- is **accessible**: WAI-ARIA roles, names and states, the keyboard of its WAI-ARIA pattern, and
  what changes announced through a polite live region (`${id}-status`); the sliders and spin
  buttons drawn from views take a screen reader's increment, decrement and set value (the core's
  `aria.actions`: UI Automation's RangeValue, TalkBack's adjust);
- follows the **text direction** (`style.textDirection: "rtl"` or an ancestor's): tracks, thumbs and
  arrow keys mirror;
- is **themed** by the window's theme tokens (`theme.colors`), light or dark, and keeps targets at
  24 px with the mouse and 44 px under a finger (`pointerCoarse`).

### Widgets

| Widget | Role | Keyboard |
| --- | --- | --- |
| `RangeSlider` | a `group` of two `slider`s, each bounded by the other (`minDistance` apart) | Arrows step, Page Up/Down a tenth, Home/End to the bounds; a press moves the nearer thumb, a drag carries it |
| `NumberInput` | `spinbutton` text field with − and + buttons | Arrow Up/Down step, Page Up/Down ten steps; Enter or blur commits, Escape reverts |
| `Stepper` | − value + (`spinbutton` without a field) | Arrows step, Page Up/Down, Home/End to min/max |
| `TokenField` | text field and a `listbox` of chips | Enter or a separator ends a token; Backspace (or Arrow Left) in the empty field goes to the last chip; Backspace/Delete remove a chip; arrows move between chips |
| `Autocomplete` | `combobox` with a `listbox` popup | typing filters (or loads); Arrow Down/Up move the active option (focus stays in the field); Enter chooses; Escape closes, then clears |
| `ColorPicker` | `group`: a saturation/brightness `slider` (2D), hue and alpha `slider`s, hex/RGB/HSL fields | Arrows, Page Up/Down, Home/End on each slider |
| `DateRangePicker` | button opening a `dialog` with the core `Calendar` | the Calendar's date grid keys; Escape closes; focus goes to the range's start and back to the button |
| `TimeInput` | `group` of hour, minute (second) `spinbutton` fields, AM/PM `spinbutton` | digits, which replace a field's (the next field takes over once one is full); Arrow Up/Down wrap; A/P on AM/PM |

### RangeSlider

`value`/`defaultValue` (`[start, end]`), `min` (0), `max` (100), `step` (1), `minDistance` (0),
`label`, `thumbLabels`, `formatValue` (`aria-valuetext`), `disabled`, `onValueChange` (every
step) and `onValueCommit` (a key, or the end of a press or drag).

### NumberInput and Stepper

`value`/`defaultValue` (`null` is an empty field), `min`, `max`, `step` (1), `precision` (the
most decimals of `step`, `min` and `max`, binary fraction noise such as `0.1 * 3`'s aside), `locale`, `useGrouping`, `label`, `stepper` (the buttons, default true),
`stepLabels`. Text is read and written in `locale` (`"de-DE"` reads `1.234,5`, French takes a plain
space for its narrow one; the locale's own digits too), rounded to `precision` and kept within
`min`/`max` (themselves rounded inward to `precision`: `max={9.5}` with `precision={0}` is 9); text that is no number (group separators where the locale groups no digits, as
`1.5` in German, included) is marked invalid and goes back to the value. Steps land on the `step`
grid from `min` and, as HTML's `stepUp`/`stepDown`, stay within `min`/`max` (from 9 under a `max`
of 9.5 with step 1, a step up is none). `Stepper` takes `formatValue` for what it shows and reads ("3 tickets").

### TokenField

`value`/`defaultValue` (`string[]`), `separators` (default `,` `;`), `validate`
(`false` or the reason announced), `allowDuplicates`, `maxTokens`, `removeLabel`. A paste is split
on the separators, and on line breaks and tabs whatever the separators (the field takes its pastes as the clipboard holds
them, through the core's `onPasteText`, before a one-line field drops those); what is left after
the last one stays in the field, as does a token turned down, to be put right.

### Autocomplete

`options` (filtered by `filter`, the label containing the text by default) or `loadOptions(query,
signal)` returning options or a promise of them: each new text aborts the request before it, and an
aborted answer is dropped; while it loads, the suggestions for the text before stay shown, busy,
and none can be chosen. `onSelect(option)`, `openOnFocus`, `emptyText`, `loadingText`. The text
that matches is bold in each suggestion; how many there are (or that they are loading) is announced.

### ColorPicker

`value`/`defaultValue` (any colour `parseColor` reads: `#rgb`, `#rrggbbaa`, `rgb()`, `hsl()`…),
`format` (`hex`, `rgb` or `hsl`: what `onValueChange` hands back, and the fields shown first),
`alpha` (default true). The hue is kept through greys and black. `parseColor`, `formatColor` and
the RGB/HSV/HSL conversions are exported. **No eyedropper**: Tarve has no API that reads the
screen's pixels (only its own window's), so a picker cannot sample colours from other apps.

### DateRangePicker

`value`/`defaultValue` (`{ start, end }`, `YYYY-MM-DD`), `open`, `month` (`YYYY-MM`), `min`, `max`,
`weekStartsOn`, `isDateDisabled`, `locale` (how the button writes the dates), `label`,
`placeholder`. The first date picked starts the range, the second ends it either way round. It uses
the core `Calendar`'s `rangeStart`/`rangeEnd` and `autoFocus`.

### TimeInput

`value`/`defaultValue` (`HH:mm`, or `HH:mm:ss` with `seconds`, 24-hour; `""` for none),
`hourCycle` (`h12` or `h23`; the locale's clock without it), `locale` (its clock and AM/PM names),
`minuteStep`. An incomplete time is `""`.

### Locale helpers

`parseLocaleNumber`, `formatLocaleNumber`, `numberSymbols`, `localeHourCycle`, `dayPeriods` and
`formatLocaleDate` read a locale's conventions from what `Intl` formats, so they work alike on Bun,
Node.js and txiki.js (whose `Intl` formats from the same ICU data but fills no `formatToParts`).

## Commands

Every widget below is controlled or uncontrolled (pass `value`/`open`/`selectedKeys`… with its change callback, or `default…` and let it keep the state), follows a WAI-ARIA pattern with names screen readers read, mirrors right to left (inside `textDirection: "rtl"`), takes its colours from the theme and grows to a finger's 44 px on a coarse pointer (Android, a touch screen).

### Toolbar

```tsx
import { Text } from "@tarve/core";
import { Toolbar } from "@tarve/ui-extra";

<Toolbar id="format" label="Formatting" items={[
  { type: "group", key: "style", label: "Text style", items: [
    { type: "toggle", key: "bold", label: "Bold", icon: <Text weight={700}>B</Text>, shortcut: "Ctrl+B", pressed: bold, onPressedChange: on => { bold = on; } },
    { type: "toggle", key: "italic", label: "Italic", defaultPressed: false },
  ] },
  { type: "separator", key: "s1" },
  { type: "button", key: "undo", label: "Undo", showLabel: true, onClick: undo },
  { type: "menu", key: "insert", label: "Insert", items: [{ value: "image", label: "Image" }, { type: "separator" }, { value: "link", label: "Link", shortcut: "Ctrl+K" }], onSelect: insert },
  { type: "split", key: "save", label: "Save", onClick: save, items: [{ value: "as", label: "Save as…" }], onSelect: saveAs },
]} />
```

WAI-ARIA toolbar: one Tab stop, Left/Right (Up/Down with `orientation="vertical"`), Home and End move between its controls. Toggle buttons are `aria-pressed`; a menu button opens on a press, Enter, Space, ArrowDown (first item) or ArrowUp (last item) — in a vertical toolbar, where Up and Down move on, on a press, Enter or Space — its menu roves, takes type-ahead, chooses with Enter, gives focus back to its button on Escape and closes as Tab moves on. Items that do not fit move, in order, into a **More** menu at the end (`overflowLabel`), groups and menus flattened between separators, and come back as the toolbar grows. Item node ids are `${id}-${key}`.

### SplitButton

```tsx
<SplitButton id="send" label="Send" onClick={send} items={[{ value: "later", label: "Send later" }]} onSelect={value => …} variant="default" />
```

The main part runs the action; the arrow (`${id}-menu-button`, named `More options for <label>`) is a menu button as above. `open`/`defaultOpen`/`onOpenChange`, `size` (`sm`, `default`, `lg`), `variant` (`default`, `secondary`, `outline`, `ghost`).

### EditableText

```tsx
<EditableText id="title" label="Title" value={title} onValueChange={next => { title = next; }}
  validate={draft => draft.trim() ? undefined : "The title cannot be empty"} />
```

A press, Enter or Space turns the text into a field with its text selected; Enter commits, Escape cancels (focus goes back to the text), leaving the field commits (`commitOnBlur={false}` cancels instead). A draft `validate` rejects stays in the field, `aria-invalid`, with its error in an alert. `editing`/`defaultEditing`/`onEditingChange`, `placeholder`, `maxLength`, `size`, `disabled`.

### GridView

```tsx
<GridView id="photos" label="Photos" items={photos} itemKey={photo => photo.id} itemLabel={photo => photo.name}
  itemWidth={120} itemHeight={96} gap={8} selectionMode="multiple" selectedKeys={selected} onSelectionChange={keys => { selected = keys; }}
  onItemActivate={open} renderItem={(photo, { selected, active }) => <Thumbnail photo={photo} selected={selected} />} />
```

A virtualized grid (WAI-ARIA grid with `aria-activedescendant`): as many columns as `itemWidth` fits (or `columns`), only the rows in view mounted, so 100,000 items cost what the visible ones do. One Tab stop; the arrows move by item and row, Home/End to a row's ends, Ctrl/Cmd+Home/End to the first and last item, Page Up/Down by a page, Enter (or a double click) activates. `selectionMode`: `single` (the default; the arrows select, `selectionFollowsFocus`), `multiple` (Space toggles, Shift with a move extends from the anchor, Ctrl/Cmd+A selects all; a click selects one, Ctrl/Cmd+click toggles, Shift+click extends, a drag from a press draws a selection rectangle and scrolls at the edges; a finger's tap toggles once something is selected) or `none`. Omit `height` to fill the parent. `offset`/`defaultOffset`/`onScroll`.

`gridLayout`, `gridIndexAt`, `gridItemsIn` and `gridMove` are the geometry it uses, exported for custom grids.

Scrolling 100,000 items (`bun packages/ui-extra/bench/grid-scroll.tsx`, headless): one wheel step re-renders only the mounted rows, about 230 nodes whatever the item count.

### FindBar

```tsx
import { FindBar, createTextFindProvider } from "@tarve/ui-extra";

const find = createTextFindProvider({ text: () => doc.text, setText: text => { doc.text = text; }, onSelect: match => reveal(match) });

<FindBar id="find" provider={find} revision={doc.version} onClose={() => { findOpen = false; }} />
<Text highlight={find.highlight()}>{doc.text}</Text>
```

Find and replace over any content through a `FindProvider` the host implements: `find(query)` (sync or async: only the newest answer counts) returns `{ count, active?, error? }`, `select(index)` shows a match, `replace`/`replaceAll` (optional: without them there is no replace row) and `clear()`. The bar shows the count ("3 of 12", read politely by screen readers), steps with Enter and Shift+Enter or its buttons, toggles match case, whole word and regular expressions (an invalid one is announced, as is any error the provider throws or rejects with), replaces the current match with Enter in the replace field and all of them with Ctrl/Cmd+Enter ("Replaced 3 matches" stays through the search again the change brings, until the user changes the search or the replacement), and closes on Escape. `revision` tells it the content changed: bump it on every change (a version counter; a length stays the same through a replace of the same length). Its `ref` gets `{ focus, next, previous, search }` for the app's own Ctrl+F, F3 and Shift+F3.

`createTextFindProvider` searches one text and gives its `highlight` prop; `createListFindProvider({ count, text, setText, onSelect })` searches a list's items in order and gives each item's `highlightFor(item)`. `findMatches` and `replaceMatches` are the search and replace they use (UTF-16 offsets; replacements expand `$1`, `$<name>` and `$&` for regular expressions).

### ShortcutRecorder

```tsx
import { createApp } from "@tarve/core";
import { ShortcutRecorder, attachShortcutRecorders } from "@tarve/ui-extra";

const app = createApp(App, { keyboardEvents: true });
attachShortcutRecorders(app);

<ShortcutRecorder id="save-keys" label="Save" value={keys.save} shortcuts={keys.all} entryId="save"
  onRecordingChange={on => { paused = on; }} onValueChange={next => { keys.save = next; }} />
```

A press, Enter or Space starts recording; the next chord with Ctrl, Alt or Meta (or an F-key; any key with `allowBareKeys`) is kept, Backspace or Delete clears, Escape or leaving cancels. Shortcuts are in `normalizeHotkey`'s form, as `app.registerHotkey` takes them, and shown as the platform writes them (`Ctrl+Shift+K`, `Win+Left`/`Super+Left`, `⌃⇧K`; `platform` overrides the host's). A shortcut another entry of `shortcuts` takes is refused (`allowConflicts` keeps it and reports `change.conflicts`), matched as app hotkeys match a press, by the names the `keyboard` event gives it: its `shortcut` (a Russian layout's `.` on the US slash key is `Ctrl+/`, as hotkeys take it) and, for a letter of another script, its `shortcutFallback`, the US key at the same place (`Ctrl+С` conflicts with `Ctrl+C`). `keys="physical"` records such a letter as its US key, so the shortcut reads the same on every layout; Latin layouts keep their own keys, as hotkeys do. Recorders hear keys through `keyboardEvents` (each press's DOM `key`/`code`, modifiers and shortcut names); pause the app's own hotkeys while `onRecordingChange` says it records.

`readChord`, `formatShortcut`, `shortcutKeys`, `modifierNames`, `ariaKeyShortcuts`, `shortcutConflicts` and `chosenShortcut` are the pieces it uses.

## Runtimes

Bun, Node.js (`tarve run --runtime node`) and txiki.js executables behave the same. The input
widgets' tests (`packages/ui-extra/test`) run headless with [`@tarve/test`](../test):
`bun test packages/ui-extra`, and `bun run smoke:ui-extra-runtimes` runs them again under
`node --test` and in a txiki.js executable. `bun run smoke:runtime-parity ui-extra` drives the
gallery (`examples/ui-extra`, `bun run ui-extra` in `examples/`) on each.
`bun run smoke:ui-extra-accessibility` reads the range slider, the autocomplete, the toolbar and
the grid view through Windows UI Automation.
