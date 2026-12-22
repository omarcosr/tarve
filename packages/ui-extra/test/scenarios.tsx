// The package's tests, as plain async functions: test/scenarios.test.ts runs them under `bun test`
// and `node --test`, test/txiki.ts in a txiki.js executable (scripts/smoke-ui-extra-runtimes.ts).
import { Button, Column, darkTheme, lightTheme, type AccessibleAction } from "@tarve/core";
import { fireEvent, render, waitFor, type RenderResult, type TestElement } from "@tarve/test";
import {
  Autocomplete, ColorPicker, DateRangePicker, NumberInput, RangeSlider, Stepper, TimeInput, TokenField,
  dayPeriods, formatLocaleDate, formatLocaleNumber, localeHourCycle, parseColor, parseLocaleNumber,
  type AutocompleteOption, type DateRange, type RangeValue,
} from "../src/index";

export interface Scenario { name: string; run: () => Promise<void> }

function equal(actual: unknown, expected: unknown, what: string): void {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) {
    throw new Error(`${what}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
  }
}

const valueNow = (element: TestElement) => element.node.aria?.valueNow;
const focused = async (view: RenderResult) => (await view.app.inspect()).focused;

/** A screen reader's action on a node by its own `aria.actions`, as native sends it. */
const ask = (view: RenderResult, id: string, action: AccessibleAction, value?: number) =>
  view.fireEvent.native(value === undefined ? { type: "accessibleAction", id, node: id, action } : { type: "accessibleAction", id, node: id, action, value });

/** A mouse press at a fraction of an element's box, moved to others before it is released. */
async function drag(view: RenderResult, element: TestElement, ...stops: [number, number][]): Promise<void> {
  const box = (await view.box(element))!;
  const at = ([x, y]: [number, number]) => ({ x: box.x + box.width * x, y: box.y + box.height * y });
  view.app.debug({ type: "input", action: "move", ...at(stops[0]!) });
  view.app.debug({ type: "input", action: "down", clickCount: 1 });
  for (const stop of stops.slice(1)) {
    view.app.debug({ type: "input", action: "move", ...at(stop) });
    await view.settle();
  }
  view.app.debug({ type: "input", action: "up" });
  await view.settle();
}

const fruits: AutocompleteOption[] = ["Apple", "Banana", "Mango", "Orange", "Pear"].map(label => ({ value: label.toLowerCase(), label }));

export const scenarios: Scenario[] = [
  {
    name: "locale: numbers are read and written with each locale's separators, times on its clock",
    async run() {
      equal(parseLocaleNumber("1.234,5", "de-DE"), 1234.5, "de-DE parse");
      equal(parseLocaleNumber("1,234.5", "en-US"), 1234.5, "en-US parse");
      // French groups with a narrow no-break space; a plain one typed is read the same.
      equal(parseLocaleNumber("1 234,5", "fr-FR"), 1234.5, "fr-FR parse");
      equal(parseLocaleNumber("-0,25", "pt-BR"), -0.25, "pt-BR negative");
      equal(parseLocaleNumber("12abc", "en-US"), undefined, "not a number");
      // Group separators where the locale groups no digits: no number, not one ten times as big.
      equal([parseLocaleNumber("1.5", "de-DE"), parseLocaleNumber("1,5", "en-US"), parseLocaleNumber("1234.567", "de-DE"), parseLocaleNumber("1.234.5", "de-DE")],
        [undefined, undefined, undefined, undefined], "groups that do not fit");
      equal([parseLocaleNumber("12.345.678,9", "de-DE"), parseLocaleNumber("1,5", "de-DE"), parseLocaleNumber("1.5", "en-US")], [12345678.9, 1.5, 1.5], "groups that fit");
      equal(formatLocaleNumber(1234.5, "de-DE", 2), "1.234,50", "de-DE format");
      equal(formatLocaleNumber(1234.5, "en-US", 1), "1,234.5", "en-US format");
      equal(formatLocaleNumber(-0.001, "en-US", 2), "0.00", "what rounds to zero has no minus");
      equal([localeHourCycle("en-US"), localeHourCycle("de-DE"), localeHourCycle("ja-JP")], ["h12", "h23", "h23"], "hour cycles");
      equal(dayPeriods("en-US"), ["AM", "PM"], "en-US day periods");
      equal(formatLocaleDate("2024-03-05", "en-US"), "Mar 5, 2024", "en-US date");
    },
  },
  {
    name: "RangeSlider: two slider thumbs, each bounded by the other, stepped by the keyboard",
    async run() {
      const changes: RangeValue[] = [];
      const view = await render(
        <RangeSlider id="price" label="Price" defaultValue={[20, 80]} step={5} minDistance={10}
          formatValue={value => `€${value}`} onValueChange={value => changes.push(value)} />,
      );
      const start = view.getByRole("slider", { name: "Price minimum" });
      const end = view.getByRole("slider", { name: "Price maximum" });
      equal([valueNow(start), start.node.aria?.valueMin, start.node.aria?.valueMax, start.node.aria?.valueText], [20, 0, 80, "€20"], "start thumb");
      equal([valueNow(end), end.node.aria?.valueMin, end.node.aria?.valueMax], [80, 20, 100], "end thumb");
      await fireEvent.key("ArrowRight", start);
      await fireEvent.key("PageUp", start);
      equal(valueNow(start), 35, "ArrowRight then PageUp");
      await fireEvent.key("End", start);
      equal(valueNow(start), 70, "End stops minDistance short of the other thumb");
      await fireEvent.key("Home", end);
      equal(valueNow(end), 80, "Home stops minDistance past the other thumb");
      await fireEvent.key("ArrowDown", end);
      equal(valueNow(end), 80, "no closer than minDistance");
      equal(changes, [[25, 80], [35, 80], [70, 80]], "changes");
    },
  },
  {
    name: "RangeSlider: a press moves the nearer thumb and a drag carries it; right to left mirrors keys and pointer",
    async run() {
      const commits: RangeValue[] = [];
      let value: RangeValue = [20, 80];
      const view = await render(() => (
        <RangeSlider id="r" label="Range" value={value} onValueChange={next => { value = next; }} onValueCommit={next => commits.push(next)}
          style={{ width: 400 }} />
      ));
      await drag(view, view.getByTestId("r"), [0.75, 0.5], [0.95, 0.5]);
      equal(value, [20, 95], "the end thumb, nearer 75, dragged to 95");
      equal(commits, [[20, 95]], "committed once, on release");
      equal(await focused(view), "r-end", "the moved thumb takes focus");

      let rtl: RangeValue = [20, 80];
      const mirrored = await render(() => (
        <RangeSlider id="m" label="Mirrored" value={rtl} onValueChange={next => { rtl = next; }} style={{ width: 400, textDirection: "rtl" }} />
      ));
      await fireEvent.key("ArrowLeft", mirrored.getByTestId("m-start"));
      equal(rtl, [21, 80], "ArrowLeft raises the value right to left");
      // Right to left the minimum is at the right: a press at 90% of the width is near 10.
      await drag(mirrored, mirrored.getByTestId("m"), [0.9, 0.5]);
      equal(rtl, [10, 80], "the start thumb moved to the press");

      // Thumbs together at max: the way the drag goes picks the thumb, the one that can follow it.
      let tied: RangeValue = [100, 100];
      const together = await render(() => (
        <RangeSlider id="t" label="Tied" value={tied} onValueChange={next => { tied = next; }} style={{ width: 400 }} />
      ));
      await drag(together, together.getByTestId("t"), [1.02, 0.5], [0.5, 0.5]);
      equal([tied, await focused(together)], [[50, 100], "t-start"], "dragged toward min: the start thumb");
    },
  },
  {
    name: "RangeSlider: both thumbs stay on the step grid from min, without binary fraction noise",
    async run() {
      let pair: RangeValue = [12, 50];
      const view = await render(() => (
        <RangeSlider id="g" label="Grid" value={pair} step={5} onValueChange={next => { pair = next; }} />
      ));
      await fireEvent.key("ArrowDown", view.getByTestId("g-end"));
      equal(pair, [12, 45], "the end steps on the grid from min, not from the start thumb");

      let fine: RangeValue = [0.1, 0.5];
      const decimal = await render(() => (
        <RangeSlider id="d" label="Fine" min={0} max={1} step={0.1} minDistance={0.2} value={fine} onValueChange={next => { fine = next; }} />
      ));
      const end = decimal.getByTestId("d-end");
      await fireEvent.key("ArrowLeft", end);
      equal([fine, valueNow(end)], [[0.1, 0.4], 0.4], "a step of 0.1");
      await fireEvent.key("Home", end);
      equal([fine, valueNow(end)], [[0.1, 0.3], 0.3], "Home: minDistance past the start");
    },
  },
  {
    name: "RangeSlider: a max with more decimals than the step is never rounded past, and bounds carry no binary fraction noise",
    async run() {
      let pair: RangeValue = [10, 10.55];
      const view = await render(() => (
        <RangeSlider id="x" label="Max" max={10.55} minDistance={0.3} value={pair} onValueChange={next => { pair = next; }} />
      ));
      await fireEvent.key("ArrowRight", view.getByTestId("x-end"));
      equal(pair, [10, 10.55], "the end thumb stays at max");

      let noisy: RangeValue = [0, 0.1 * 7];
      const noise = await render(() => (
        <RangeSlider id="z" label="Noise" max={0.1 * 7} step={0.1} value={noisy} onValueChange={next => { noisy = next; }} />
      ));
      const end = noise.getByTestId("z-end");
      await fireEvent.key("ArrowLeft", end);
      equal([noisy, valueNow(end)], [[0, 0.6], 0.6], "a max of 0.1 * 7: a step down to 0.6, without noise");

      const reported: RangeValue[] = [];
      const bounds = await render(
        <RangeSlider id="b" label="Bounds" min={0.1 * 3} max={0.1 * 7} step={0.1} onValueChange={next => reported.push(next)} />,
      );
      const low = bounds.getByTestId("b-start"), high = bounds.getByTestId("b-end");
      equal([valueNow(low), low.node.aria?.valueMin, valueNow(high), high.node.aria?.valueMax], [0.3, 0.3, 0.7, 0.7],
        "uncontrolled, min 0.1 * 3 and max 0.1 * 7: the thumbs start at and are bounded by 0.3 and 0.7");
      await fireEvent.key("ArrowRight", low);
      equal(reported, [[0.4, 0.7]], "a step up reports both without noise");
    },
  },
  {
    name: "RangeSlider: themed by the window's theme, light or dark",
    async run() {
      const light = await render(<RangeSlider id="t" label="Theme" />, { theme: lightTheme });
      equal(light.getByTestId("t-range").node.style.background, lightTheme.colors.primary, "light fill");
      const dark = await render(<RangeSlider id="t" label="Theme" />, { theme: darkTheme });
      equal(dark.getByTestId("t-range").node.style.background, darkTheme.colors.primary, "dark fill");
    },
  },
  {
    name: "NumberInput: a spin button typed in the locale, committed rounded and bounded, stepped by keys and buttons",
    async run() {
      const values: (number | null)[] = [];
      const view = await render(
        <NumberInput id="amount" label="Amount" locale="de-DE" defaultValue={1234.5} step={0.25} max={5000} onValueChange={next => values.push(next)} />,
      );
      const field = view.getByRole("spinbutton", { name: "Amount" });
      equal(field.value, "1.234,50", "written in German, two decimals from the step");
      await fireEvent.type(field, "2.000,3{Enter}", { clear: true });
      equal(values, [2000.3], "read in German");
      equal(field.value, "2.000,30", "rewritten");
      await fireEvent.key("ArrowUp", field);
      // Off the step grid, the first step lands on it.
      equal(values.at(-1), 2000.5, "ArrowUp");
      await fireEvent.type(field, "zwei{Enter}", { clear: true });
      equal(field.value, "2.000,50", "text that is no number goes back to the value");
      await fireEvent.type(field, "99999{Enter}", { clear: true });
      equal(values.at(-1), 5000, "kept within max");
      equal(view.getByRole("button", { name: "Increase" }).disabled, true, "+ is off at max");
      await fireEvent.click(view.getByRole("button", { name: "Decrease" }));
      equal([values.at(-1), field.node.aria?.valueNow, field.node.aria?.valueMax], [4999.75, 4999.75, 5000], "− steps down");
      await fireEvent.type(field, "{Enter}", { clear: true });
      equal(values.at(-1), null, "an emptied field is null");
    },
  },
  {
    name: "NumberInput: rounds as Intl writes numbers, never shows -0, and reads groups that do not fit as no number",
    async run() {
      const values: (number | null)[] = [];
      const view = await render(<NumberInput id="n" label="Amount" locale="en-US" precision={2} defaultValue={1} onValueChange={next => values.push(next)} />);
      const field = view.getByRole("spinbutton", { name: "Amount" });
      await fireEvent.type(field, "1.005{Enter}", { clear: true });
      equal([values, field.value], [[1.01], "1.01"], "1.005 rounds up, as Intl writes it");
      await fireEvent.type(field, "-0.001{Enter}", { clear: true });
      equal([values.at(-1), field.value], [0, "0.00"], "no minus on a zero");

      const german: (number | null)[] = [];
      const de = await render(<NumberInput id="de" label="Betrag" locale="de-DE" defaultValue={2} step={0.5} onValueChange={next => german.push(next)} />);
      const betrag = de.getByRole("spinbutton", { name: "Betrag" });
      await fireEvent.type(betrag, "1.5", { clear: true });
      equal(betrag.node.aria?.invalid, true, "1.5 is no German number: shown as invalid");
      await fireEvent.key("Enter", betrag);
      equal([german, betrag.value], [[], "2,0"], "not committed as 15");
    },
  },
  {
    name: "Stepper: a focusable spin button stepped by arrows, Page keys and Home/End, within min and max",
    async run() {
      let value = 2;
      const view = await render(() => (
        <Stepper id="tickets" label="Tickets" value={value} min={1} max={8} formatValue={n => `${n} tickets`} onValueChange={next => { value = next; }} />
      ));
      const spin = view.getByRole("spinbutton", { name: "Tickets" });
      equal(spin.node.aria?.valueText, "2 tickets", "value text");
      await fireEvent.key("ArrowUp", spin);
      await fireEvent.key("ArrowRight", spin);
      equal(value, 4, "two steps up");
      await fireEvent.key("End", spin);
      equal(value, 8, "End is max");
      await fireEvent.key("PageDown", spin);
      equal(value, 7, "a tenth of the range, at least a step");
      await fireEvent.key("Home", spin);
      equal([value, view.getByRole("button", { name: "Decrease" }).disabled], [1, true], "Home is min; − is off there");

      let mirrored = 2;
      const rtl = await render(() => (
        <Stepper id="r" label="Count" value={mirrored} onValueChange={next => { mirrored = next; }} style={{ textDirection: "rtl" }} />
      ));
      await fireEvent.key("ArrowLeft", rtl.getByRole("spinbutton", { name: "Count" }));
      equal(mirrored, 3, "right to left, + is on the left: ArrowLeft steps up");
    },
  },
  {
    name: "NumberInput and Stepper: within bounds with more decimals than the step, shown as reported; steps keep to the grid from min",
    async run() {
      const values: (number | null)[] = [];
      const view = await render(<NumberInput id="n" label="Amount" locale="en-US" min={0} max={9.5} defaultValue={9} onValueChange={next => values.push(next)} />);
      const field = view.getByRole("spinbutton", { name: "Amount" });
      await fireEvent.type(field, "100{Enter}", { clear: true });
      equal([values, field.value, field.node.aria?.valueMax], [[9.5], "9.5", 9.5], "typed past max: max, shown as reported");
      await fireEvent.type(field, "9{Enter}", { clear: true });
      await fireEvent.key("ArrowUp", field);
      equal([values, field.value], [[9.5, 9], "9.0"], "a step up from 9 would pass max: none is taken");

      const whole: (number | null)[] = [];
      const rounded = await render(<NumberInput id="w" label="Whole" locale="en-US" max={9.5} precision={0} onValueChange={next => whole.push(next)} />);
      const wholeField = rounded.getByRole("spinbutton", { name: "Whole" });
      await fireEvent.type(wholeField, "100{Enter}", { clear: true });
      equal([whole, wholeField.value, wholeField.node.aria?.valueMax], [[9], "9", 9], "with precision 0, max 9.5 is 9");

      const tiny: (number | null)[] = [];
      const epsilon = await render(<NumberInput id="e" label="Tiny" locale="en-US" min={Number.EPSILON} onValueChange={next => tiny.push(next)} />);
      const tinyField = epsilon.getByRole("spinbutton", { name: "Tiny" });
      await fireEvent.type(tinyField, "0{Enter}", { clear: true });
      equal([tiny[0]! >= Number.EPSILON, Number(tinyField.value) === tiny[0]], [true, true], "a min with more decimals than Intl writes: kept, shown as reported");

      let bounded = 0;
      const stepper = await render(() => (
        <Stepper id="s" label="Bounded" locale="en-US" value={bounded} min={0} max={9.5} onValueChange={next => { bounded = next; }} />
      ));
      await ask(stepper, "s", "setValue", 100);
      equal([bounded, stepper.getByTestId("s").node.aria?.valueText], [9.5, "9.5"], "a value set is kept within max");

      let grid = 0.25;
      const quarters = await render(() => (
        <Stepper id="g" label="Grid" locale="en-US" value={grid} min={0.25} step={0.5} onValueChange={next => { grid = next; }} />
      ));
      const spin = quarters.getByRole("spinbutton", { name: "Grid" });
      await fireEvent.key("ArrowUp", spin);
      await fireEvent.key("ArrowUp", spin);
      equal([grid, spin.node.aria?.valueText], [1.25, "1.25"], "0.25, 0.75, 1.25");

      let noisy = 0.1 * 3;
      const noise = await render(() => (
        <Stepper id="z" label="Noise" locale="en-US" value={noisy} min={0.1 * 3} max={0.1 * 7} step={0.1} onValueChange={next => { noisy = next; }} />
      ));
      const z = noise.getByRole("spinbutton", { name: "Noise" });
      equal([z.node.aria?.valueText, z.node.aria?.valueMin, z.node.aria?.valueMax], ["0.3", 0.3, 0.7], "bounds 0.1 * 3 and 0.1 * 7, without their noise");
      await fireEvent.key("End", z);
      equal([noisy, z.node.aria?.valueText], [0.7, "0.7"], "End: max, without noise");
    },
  },
  {
    name: "TokenField: Enter and separators make chips, a paste splits, duplicates and invalid tokens are announced",
    async run() {
      let tokens: string[] = [];
      const view = await render(() => (
        <TokenField id="tags" label="Tags" value={tokens} onValueChange={next => { tokens = next; }}
          validate={token => token.length <= 8 || `${token} is too long`} />
      ));
      const input = view.getByRole("textbox", { name: "Tags" });
      await fireEvent.type(input, "alpha,be");
      equal([tokens, input.value], [["alpha"], "be"], "a comma ends a token, the rest stays");
      await fireEvent.type(input, "ta{Enter}");
      equal(tokens, ["alpha", "beta"], "Enter ends one");
      await fireEvent.type(input, "gamma; alpha;delta-epsilon;");
      equal(tokens, ["alpha", "beta", "gamma"], "split on the separators, duplicates and invalid ones left out");
      equal(view.getByTestId("tags-status").textContent, "Added gamma. alpha is already there. delta-epsilon is too long", "announced");
      equal(input.value, "alpha,delta-epsilon", "what was turned down stays in the field to be put right");
      const options = view.getAllByRole("option");
      equal(options.map(option => [option.name, option.node.aria?.posInSet, option.node.aria?.setSize]), [["alpha", 1, 3], ["beta", 2, 3], ["gamma", 3, 3]], "chips are a listbox's options");
    },
  },
  {
    name: "TokenField: a paste splits on line breaks and tabs, which a one-line field drops; a token turned down stays to be put right",
    async run() {
      let tokens = ["alpha"];
      const view = await render(() => (
        <TokenField id="tags" label="Tags" value={tokens} onValueChange={next => { tokens = next; }}
          validate={token => token.length <= 8 || `${token} is too long`} />
      ));
      const input = view.getByRole("textbox", { name: "Tags" });
      // Native hands the field's pastes over as the clipboard holds them.
      await view.fireEvent.native({ type: "paste", id: "tags-input", text: "beta\ngamma\r\ndelta\tepsilon" });
      equal([tokens, input.value], [["alpha", "beta", "gamma", "delta"], "epsilon"], "split on line breaks and tabs, the rest left to type on");
      await fireEvent.key("Enter", input);
      equal([tokens.length, input.value], [5, ""], "Enter ends it");
      await fireEvent.type(input, "overlonged{Enter}");
      equal([tokens.length, input.value, view.getByTestId("tags-status").textContent], [5, "overlonged", "overlonged is too long"], "turned down, kept");
      await fireEvent.type(input, "beta{Enter}", { clear: true });
      equal([input.value, view.getByTestId("tags-status").textContent], ["beta", "beta is already there"], "a duplicate kept");

      let listed: string[] = [];
      const commas = await render(() => (
        <TokenField id="list" label="List" separators={[","]} value={listed} onValueChange={next => { listed = next; }} />
      ));
      const list = commas.getByRole("textbox", { name: "List" });
      await commas.fireEvent.native({ type: "paste", id: "list-input", text: "a\nb,c\nd" });
      equal([listed, list.value], [["a", "b", "c"], "d"], "line breaks end tokens whatever the separators");
      await fireEvent.key("Enter", list);
      await commas.fireEvent.native({ type: "paste", id: "list-input", text: "x\ty" });
      equal([listed, list.value], [["a", "b", "c", "d", "x"], "y"], "with none of the separators in it too");

      let full = ["x"];
      const capped = await render(() => <TokenField id="cap" label="One" value={full} maxTokens={1} onValueChange={next => { full = next; }} />);
      const one = capped.getByRole("textbox", { name: "One" });
      await fireEvent.type(one, "y{Enter}");
      equal([full, one.value, capped.getByTestId("cap-status").textContent], [["x"], "y", "No more than 1"], "past maxTokens, kept");
    },
  },
  {
    name: "TokenField: Backspace goes to the last chip and removes chips, arrows move between them, the × removes one",
    async run() {
      let tokens = ["one", "two", "three", "four"];
      const view = await render(() => (
        <TokenField id="t" label="Words" value={tokens} onValueChange={next => { tokens = next; }} />
      ));
      const input = view.getByRole("textbox", { name: "Words" });
      await fireEvent.key("Backspace", input);
      equal(await focused(view), "t-token-3", "Backspace in the empty field goes to the last chip");
      await fireEvent.key("Backspace");
      equal([tokens, await focused(view)], [["one", "two", "three"], "t-token-2"], "Backspace removes it, the one before takes focus");
      await fireEvent.key("ArrowLeft");
      await fireEvent.key("ArrowLeft");
      equal(await focused(view), "t-token-0", "ArrowLeft moves back");
      await fireEvent.key("Delete");
      equal([tokens, await focused(view)], [["two", "three"], "t-token-0"], "Delete removes it, the next takes its place");
      await fireEvent.key("ArrowRight");
      await fireEvent.key("ArrowRight");
      equal(await focused(view), "t-input", "past the last chip, the field");
      await fireEvent.click(view.getByRole("button", { name: "Remove two" }));
      equal([tokens, view.getByTestId("t-status").textContent], [["three"], "Removed two"], "the × removes its chip");
    },
  },
  {
    name: "Autocomplete: suggestions filtered as typed, the match in bold, arrows and Enter choose with focus kept in the field",
    async run() {
      const chosen: string[] = [];
      let text = "";
      const view = await render(() => (
        <Autocomplete id="fruit" label="Fruit" options={fruits} value={text} onValueChange={next => { text = next; }}
          onSelect={option => chosen.push(option.value)} />
      ));
      const field = view.getByRole("combobox", { name: "Fruit" });
      await fireEvent.type(field, "an");
      equal(field.node.aria?.expanded, true, "open while typing");
      const options = view.getAllByRole("option");
      equal(options.map(option => option.textContent), ["Banana", "Mango", "Orange"], "filtered");
      equal(view.getByTestId("fruit-status").textContent, "3 suggestions", "how many is announced");
      equal(options[0]!.children[0]!.node.runs, [{ start: 1, end: 3, style: { fontWeight: 700 } }], "the match (B·an·ana) is bold");
      await fireEvent.key("ArrowDown", field);
      await fireEvent.key("ArrowDown");
      equal([field.node.aria?.activeDescendant, options[1]!.node.aria?.selected], ["fruit-option-1", true], "the second is active");
      await fireEvent.key("ArrowUp");
      await fireEvent.key("ArrowUp");
      equal(field.node.aria?.activeDescendant, "fruit-option-2", "wraps round to the last");
      equal(await focused(view), "fruit", "focus stays in the field");
      await fireEvent.key("Enter");
      equal([text, chosen, field.node.aria?.expanded, view.queryByRole("listbox")], ["Orange", ["orange"], false, null], "Enter chooses and closes");
      await fireEvent.type(field, "x");
      equal(view.getByTestId("fruit-status").textContent, "No results", "no results announced");
      await fireEvent.key("Escape", field);
      equal(field.node.aria?.expanded, false, "Escape closes");
      await fireEvent.key("Escape", field);
      equal(text, "", "Escape again clears");
      await fireEvent.type(field, "pe");
      await fireEvent.click(view.getByRole("option", { name: "Pear" }));
      equal([text, chosen.at(-1), await focused(view)], ["Pear", "pear", "fruit"], "a press chooses too");
    },
  },
  {
    name: "Autocomplete: async suggestions load per text; an older answer is aborted and dropped",
    async run() {
      const requests: { query: string; signal: AbortSignal; resolve: (options: AutocompleteOption[]) => void }[] = [];
      const view = await render(
        <Autocomplete id="city" label="City" loadOptions={(query, signal) => new Promise(resolve => requests.push({ query, signal, resolve }))} />,
      );
      const field = view.getByRole("combobox", { name: "City" });
      await fireEvent.type(field, "l");
      equal(view.getByTestId("city-status").textContent, "Loading…", "loading is announced");
      await fireEvent.type(field, "i");
      equal([requests.map(request => request.query), requests[0]!.signal.aborted], [["l", "li"], true], "the older request is aborted");
      requests[1]!.resolve([{ value: "lis", label: "Lisbon" }, { value: "lim", label: "Lima" }]);
      await waitFor(() => equal(view.getAllByRole("option").map(option => option.textContent), ["Lisbon", "Lima"], "loaded"));
      requests[0]!.resolve([{ value: "lon", label: "London" }]);
      await view.settle();
      equal(view.getAllByRole("option").map(option => option.textContent), ["Lisbon", "Lima"], "the aborted answer is dropped");

      // While "lis" loads, what is shown is for "li": none of it can be chosen.
      await fireEvent.type(field, "s");
      equal([view.getByRole("listbox").node.aria?.busy, view.getAllByRole("option").map(option => option.disabled)], [true, [true, true]], "busy, its options off");
      await fireEvent.key("ArrowDown", field);
      await fireEvent.key("Enter");
      equal([field.value, field.node.aria?.activeDescendant], ["lis", undefined], "Enter while loading picks nothing");
      requests[2]!.resolve([{ value: "lis", label: "Lisbon" }]);
      await waitFor(() => equal(view.getAllByRole("option").map(option => option.disabled), [false], "loaded"));
      await fireEvent.key("ArrowDown", field);
      await fireEvent.key("Enter");
      equal(field.value, "Lisbon", "chosen");
    },
  },
  {
    name: "Autocomplete: a press on its own field keeps the list open; focus going elsewhere closes it",
    async run() {
      let text = "";
      const view = await render(() => (
        <Column gap={8}>
          <Autocomplete id="fruit" label="Fruit" options={fruits} value={text} onValueChange={next => { text = next; }} />
          <Button id="other">Other</Button>
        </Column>
      ));
      const field = view.getByRole("combobox", { name: "Fruit" });
      await fireEvent.type(field, "an");
      await fireEvent.click(field);
      equal([field.node.aria?.expanded, view.getAllByRole("option").length, await focused(view)], [true, 3, "fruit"], "the list stays");
      await fireEvent.click(view.getByTestId("other"));
      equal([field.node.aria?.expanded, view.queryByRole("listbox")], [false, null], "closed as focus left");
    },
  },
  {
    name: "ColorPicker: area, hue and alpha are sliders on the keyboard; hex and RGB fields; the area by pointer",
    async run() {
      let color = "#ff0000";
      const view = await render(() => (
        <ColorPicker id="c" value={color} onValueChange={next => { color = next; }} />
      ), { height: 520 });
      const area = view.getByRole("slider", { name: "Saturation and brightness" });
      equal(area.node.aria?.valueText, "Saturation 100%, brightness 100%", "area value");
      await fireEvent.key("ArrowDown", area);
      equal(color, "#fc0000", "one percent darker");
      const hue = view.getByRole("slider", { name: "Hue" });
      await fireEvent.key("End", hue);
      await fireEvent.key("PageDown", hue);
      equal(hue.node.aria?.valueText, "324°", "hue stepped");
      await fireEvent.type(view.getByRole("textbox", { name: "Hex" }), "#00ff00{Enter}", { clear: true });
      equal(color, "#00ff00", "hex typed");
      await fireEvent.key("Home", view.getByRole("slider", { name: "Alpha" }));
      equal(color, "#00ff0000", "alpha 0 writes #rrggbbaa");
      await fireEvent.key("End", view.getByRole("slider", { name: "Alpha" }));
      await fireEvent.click(view.getByText("RGB"));
      await fireEvent.type(view.getByRole("spinbutton", { name: "Red" }), "128{Enter}", { clear: true });
      equal(color, "#80ff00", "red typed");
      await drag(view, area, [0.5, 0.5]);
      equal(parseColor(color) && [Math.round(parseColor(color)!.g / 2.55)], [50], "the middle of the area: brightness 50%");
      equal(view.getByRole("img", { name: /^Selected colour/ }).name, `Selected colour ${color}`, "the swatch is named");
    },
  },
  {
    name: "DateRangePicker: opens the Calendar on the range's start, two dates make the range either way round, focus returns",
    async run() {
      let range: DateRange | null = { start: "2024-03-05", end: "2024-03-08" };
      const view = await render(() => (
        <DateRangePicker id="stay" label="Stay" locale="en-US" value={range} onValueChange={next => { range = next; }} />
      ), { height: 520 });
      const trigger = view.getByTestId("stay-trigger");
      equal(trigger.name, "Stay: Mar 5, 2024 – Mar 8, 2024", "the button reads the range");
      await fireEvent.click(trigger);
      equal([view.getByRole("dialog", { name: "Stay" }) !== null, await focused(view)], [true, "stay-calendar-day-2024-03-05"], "focus goes to the start");
      equal(["04", "05", "06", "08", "09"].map(day => view.getByTestId(`stay-calendar-day-2024-03-${day}`).node.control?.selected), [false, true, true, true, false], "the range is selected");
      await fireEvent.click(view.getByTestId("stay-calendar-day-2024-03-20"));
      equal(view.getByTestId("stay-status").textContent, "Start Mar 20, 2024. Choose the end date", "what to pick next is announced");
      await fireEvent.click(view.getByTestId("stay-calendar-day-2024-03-12"));
      equal([range, view.queryByRole("dialog"), await focused(view)], [{ start: "2024-03-12", end: "2024-03-20" }, null, "stay-trigger"], "the range, closed, focus back");
      await fireEvent.click(trigger);
      await fireEvent.key("Escape");
      equal(view.queryByRole("dialog"), null, "Escape closes");
    },
  },
  {
    name: "TimeInput: 12-hour from the locale with AM/PM; typing moves on; arrows wrap; 24-hour elsewhere",
    async run() {
      let time = "";
      const view = await render(() => (
        <TimeInput id="alarm" label="Alarm" locale="en-US" value={time} onValueChange={next => { time = next; }} />
      ));
      const hours = view.getByRole("spinbutton", { name: "Hours" });
      equal([hours.node.aria?.valueMin, hours.node.aria?.valueMax], [1, 12], "a 12-hour clock");
      await fireEvent.type(hours, "9");
      equal(await focused(view), "alarm-minute", "9 can take no second digit: on to minutes");
      await fireEvent.type(view.getByRole("spinbutton", { name: "Minutes" }), "30");
      equal(time, "09:30", "complete");
      const period = view.getByRole("spinbutton", { name: "AM/PM" });
      await fireEvent.key("ArrowUp", period);
      equal([time, period.node.aria?.valueText], ["21:30", "PM"], "PM");
      await fireEvent.key("ArrowUp", hours);
      equal(time, "22:30", "10 PM");
      await fireEvent.key("ArrowDown", view.getByRole("spinbutton", { name: "Minutes" }));
      equal(time, "22:29", "a minute back");

      let clock = "";
      const german = await render(() => (
        <TimeInput id="t" label="Zeit" locale="de-DE" value={clock} onValueChange={next => { clock = next; }} />
      ));
      equal(german.queryByRole("spinbutton", { name: "AM/PM" }), null, "no AM/PM on a 24-hour clock");
      const h = german.getByRole("spinbutton", { name: "Hours" });
      await fireEvent.key("ArrowDown", h);
      equal(h.value, "23", "ArrowDown from empty wraps to 23");
      await fireEvent.type(german.getByRole("spinbutton", { name: "Minutes" }), "7");
      equal(clock, "23:07", "7 tens of minutes is too many: 07");
    },
  },
  {
    name: "TimeInput: digits typed into a segment that shows some replace them, wherever the caret is",
    async run() {
      let time = "09:30";
      const view = await render(() => (
        <TimeInput id="t" label="Time" locale="en-GB" value={time} onValueChange={next => { time = next; }} />
      ));
      const hours = view.getByRole("spinbutton", { name: "Hours" });
      // The press puts the caret between the two digits.
      await fireEvent.click(hours);
      for (const digit of "14") await fireEvent.type(hours, digit);
      equal([time, await focused(view)], ["14:30", "t-minute"], "typed over the hours, then on to the minutes");
      const minutes = view.getByRole("spinbutton", { name: "Minutes" });
      for (const digit of "45") await fireEvent.type(minutes, digit);
      equal(time, "14:45", "the minutes, focused with the caret after their digits, typed over too");
      await fireEvent.key("ArrowUp", minutes);
      for (const digit of "50") await fireEvent.type(minutes, digit);
      equal(time, "14:50", "after a step too");
      await fireEvent.type(minutes, "x");
      equal([time, minutes.value], ["14:50", "50"], "what is no digit changes nothing");
    },
  },
  {
    name: "TimeInput: the locale's clock and AM/PM names are read once, not on every render",
    async run() {
      let time = "09:30";
      const view = await render(() => (
        <TimeInput id="cache" label="Time" locale="en-US" value={time} onValueChange={next => { time = next; }} />
      ));
      const intl = Intl as { DateTimeFormat: typeof Intl.DateTimeFormat };
      const original = intl.DateTimeFormat;
      let made = 0;
      intl.DateTimeFormat = function (...args: ConstructorParameters<typeof Intl.DateTimeFormat>) {
        made += 1;
        return new original(...args);
      } as unknown as typeof Intl.DateTimeFormat;
      try {
        const minutes = view.getByRole("spinbutton", { name: "Minutes" });
        for (let step = 0; step < 3; step++) await fireEvent.key("ArrowUp", minutes);
        equal(time, "09:33", "three renders");
      } finally {
        intl.DateTimeFormat = original;
      }
      equal(made, 0, "no DateTimeFormat made as it renders again");
    },
  },
  {
    name: "ColorPicker: a controlled hsl() value given back keeps each small step, though hsl() rounds it",
    async run() {
      let color = "hsl(217, 91%, 60%)";
      const view = await render(() => (
        <ColorPicker id="h" format="hsl" value={color} onValueChange={next => { color = next; }} />
      ), { height: 520 });
      const area = view.getByRole("slider", { name: "Saturation and brightness" });
      equal(area.node.aria?.valueText, "Saturation 76%, brightness 96%", "read from hsl()");
      for (let step = 0; step < 8; step++) await fireEvent.key("ArrowRight", area);
      equal(area.node.aria?.valueText, "Saturation 84%, brightness 96%", "eight steps right");

      let dark = "#203040";
      const other = await render(() => (
        <ColorPicker id="d" format="hsl" value={dark} onValueChange={next => { dark = next; }} />
      ), { height: 520 });
      const darkArea = other.getByRole("slider", { name: "Saturation and brightness" });
      equal(darkArea.node.aria?.valueText, "Saturation 50%, brightness 25%", "read from hex");
      await fireEvent.key("ArrowUp", darkArea);
      equal([darkArea.node.aria?.valueText, dark.startsWith("hsl(")], ["Saturation 50%, brightness 26%", true], "one step brighter, kept");
    },
  },
  {
    name: "Screen readers' increment, decrement and set value reach the sliders and spin buttons drawn from views",
    async run() {
      let range: RangeValue = [20, 80];
      let tickets = 2;
      let time = "09:30";
      let color = "#ff0000";
      const view = await render(() => (
        <Column gap={12}>
          <RangeSlider id="price" label="Price" value={range} step={5} onValueChange={next => { range = next; }} />
          <Stepper id="tickets" label="Tickets" value={tickets} min={1} max={8} onValueChange={next => { tickets = next; }} />
          <TimeInput id="alarm" label="Alarm" locale="en-US" value={time} onValueChange={next => { time = next; }} />
          <ColorPicker id="c" value={color} onValueChange={next => { color = next; }} />
        </Column>
      ), { height: 900 });
      for (const id of ["price-start", "price-end", "tickets", "alarm-period", "c-area", "c-hue", "c-alpha"]) {
        equal(view.getByTestId(id).node.aria?.actions, ["increment", "decrement", "setValue"], `${id} takes them`);
      }
      await ask(view, "price-start", "increment");
      await ask(view, "price-end", "setValue", 62);
      equal(range, [25, 60], "a step up; a value set, on the grid");
      await ask(view, "price-end", "setValue", 10);
      equal(range, [25, 25], "no lower than the start");
      await ask(view, "tickets", "decrement");
      equal(tickets, 1, "a step down");
      await ask(view, "tickets", "setValue", 6);
      equal(tickets, 6, "set");
      await ask(view, "alarm-period", "increment");
      equal(time, "21:30", "PM");
      await ask(view, "c-hue", "setValue", 120);
      equal(color, "#00ff00", "the hue set");
      await ask(view, "c-area", "decrement");
      equal(valueNow(view.getByTestId("c-area")), 99, "the saturation a step down");
      await ask(view, "c-alpha", "setValue", 50);
      equal(color, "#03ff0380", "the alpha set: half transparent");
    },
  },
];
