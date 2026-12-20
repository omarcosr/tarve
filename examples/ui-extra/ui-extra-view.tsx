// The @tarve/ui-extra gallery: every input widget, controlled, with the theme, the text direction
// and the locale switchable. ui-extra.tsx runs it.
import { Card, Column, Row, Scroll, Select, Switch, Text, Window, darkTheme, lightTheme, theme, type Child } from "@tarve/core";
import {
  Autocomplete, ColorPicker, DateRangePicker, NumberInput, RangeSlider, Stepper, TimeInput, TokenField,
  type AutocompleteOption, type DateRange, type RangeValue,
} from "@tarve/ui-extra";

const c = theme.colors;
const countries: AutocompleteOption[] = [
  "Argentina", "Australia", "Austria", "Belgium", "Brazil", "Canada", "Chile", "Denmark", "Finland", "France", "Germany",
  "India", "Ireland", "Israel", "Italy", "Japan", "Mexico", "Netherlands", "Norway", "Portugal", "Spain", "Sweden",
].map(name => ({ value: name.toLowerCase(), label: name }));

const state = {
  dark: false,
  rtl: false,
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

export function App() {
  const money = (value: number) => new Intl.NumberFormat(state.locale, { style: "currency", currency: "EUR", maximumFractionDigits: 0 }).format(value);
  return (
    <Window title="Tarve — UI extra" width={1120} height={860} minWidth={420} minHeight={480} theme={state.dark ? darkTheme : lightTheme}>
      <Scroll flex={1}>
        <Column gap={20} padding={28} style={{ width: "100%", textDirection: state.rtl ? "rtl" : "ltr" }}>
          <Row gap={20} style={{ wrap: true, align: "center" }}>
            <Text size={24} weight={650}>UI extra</Text>
            <Switch id="dark" label="Dark" checked={state.dark} onCheckedChange={next => { state.dark = next; }} />
            <Switch id="rtl" label="Right to left" checked={state.rtl} onCheckedChange={next => { state.rtl = next; }} />
            <Select id="locale" value={state.locale} style={{ width: 160 }} options={[
              { value: "en-US", label: "English (US)" }, { value: "de-DE", label: "Deutsch" }, { value: "pt-BR", label: "Português (BR)" },
              { value: "he-IL", label: "עברית" }, { value: "ja-JP", label: "日本語" },
            ]} onValueChange={next => { state.locale = next; }} />
          </Row>
          <Row gap={16} style={{ wrap: true, align: "start" }}>
            <Section title="Range slider" value={`${money(state.price[0])} – ${money(state.price[1])}`}>
              <RangeSlider id="price" label="Price" value={state.price} min={0} max={1000} step={10} minDistance={50}
                formatValue={money} onValueChange={next => { state.price = next; }} style={{ width: "100%" }} />
            </Section>
            <Section title="Number input and stepper" value={`${state.amount ?? "empty"} · ${state.guests} guests`}>
              <NumberInput id="amount" label="Amount" value={state.amount} min={0} step={0.5} precision={2} locale={state.locale}
                onValueChange={next => { state.amount = next; }} />
              <Stepper id="guests" label="Guests" value={state.guests} min={1} max={12}
                formatValue={n => `${n} ${n === 1 ? "guest" : "guests"}`} onValueChange={next => { state.guests = next; }} />
            </Section>
            <Section title="Token field" value={state.tags.join(", ") || "no tags"}>
              <TokenField id="tags" label="Tags" placeholder="Add tags…" value={state.tags} onValueChange={next => { state.tags = next; }}
                validate={tag => /^[\p{L}\d-]+$/u.test(tag) || `${tag}: letters, digits and dashes only`} style={{ width: "100%" }} />
            </Section>
            <Section title="Autocomplete" value={`${state.country || "—"} · ${state.city || "—"}`}>
              <Autocomplete id="country" label="Country" placeholder="Country" options={countries} value={state.country}
                onValueChange={next => { state.country = next; }} style={{ width: "100%" }} />
              <Autocomplete id="city" label="City" placeholder="City (loaded as you type)" loadOptions={searchCities} value={state.city}
                onValueChange={next => { state.city = next; }} style={{ width: "100%" }} />
            </Section>
            <Section title="Colour picker" value={state.color}>
              <ColorPicker id="color" label="Accent colour" value={state.color} onValueChange={next => { state.color = next; }}
                style={{ width: "100%", padding: 0, borderWidth: 0 }} />
            </Section>
            <Section title="Date range and time" value={`${state.stay ? `${state.stay.start} → ${state.stay.end}` : "no dates"} · ${state.time || "no time"}`}>
              <DateRangePicker id="stay" label="Stay" locale={state.locale} value={state.stay} onValueChange={next => { state.stay = next; }}
                style={{ width: "100%" }} />
              <TimeInput id="time" label="Check-in time" locale={state.locale} value={state.time} onValueChange={next => { state.time = next; }} />
            </Section>
          </Row>
        </Column>
      </Scroll>
    </Window>
  );
}
