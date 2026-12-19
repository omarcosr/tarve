// The app scripts/smoke-ui-extra-accessibility.ps1 reads through UI Automation: a RangeSlider and
// an Autocomplete as a screen reader meets them.
import { Column, Text, Window, createApp } from "@tarve/core";
import { Autocomplete, RangeSlider, type RangeValue } from "../packages/ui-extra/src/index";

let price: RangeValue = [20, 80];
let country = "";
const countries = ["Canada", "Finland", "France", "Germany", "Japan", "Portugal"].map(label => ({ value: label.toLowerCase(), label }));

const app = createApp(() => (
  <Window title="UI extra accessibility smoke" width={480} height={420}>
    <Column gap={18} padding={24}>
      <RangeSlider id="price" label="Price" value={price} step={5} formatValue={value => `${value} euros`} onValueChange={next => { price = next; }} />
      <Autocomplete id="country" label="Country" options={countries} value={country} onValueChange={next => { country = next; }} />
      <Text id="chosen">{`Chosen ${country || "nothing"}`}</Text>
    </Column>
  </Window>
));
await app.ready;
await app.closed;
