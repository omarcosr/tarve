# @tarve/ui-extra

Input widgets for [Tarve](https://github.com/omarcosr/tarve) apps that the core leaves out, built on
its public components only: a two-thumb range slider, a number input and a stepper, a token field,
an autocomplete, a colour picker, a date range picker and a time input.

```sh
bun add @tarve/ui-extra
```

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

## Widgets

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
step's decimals), `locale`, `useGrouping`, `label`, `stepper` (the buttons, default true),
`stepLabels`. Text is read and written in `locale` (`"de-DE"` reads `1.234,5`, French takes a plain
space for its narrow one; the locale's own digits too), rounded to `precision` and kept within
`min`/`max`; text that is no number (group separators where the locale groups no digits, as
`1.5` in German, included) is marked invalid and goes back to the value. Steps land on the `step`
grid from `min`. `Stepper` takes `formatValue` for what it shows and reads ("3 tickets").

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

## Runtimes

Bun, Node.js and txiki.js. The tests (`packages/ui-extra/test`) run headless with
[`@tarve/test`](../test): `bun test packages/ui-extra`, and `bun run smoke:ui-extra-runtimes` runs
them again under `node --test` and in a txiki.js executable. `bun run smoke:ui-extra-accessibility`
reads the range slider and the autocomplete through Windows UI Automation. The gallery is
`examples/ui-extra` (`bun run ui-extra` in `examples/`).
