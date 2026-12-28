//! A RadioGroup, Tabs and a Slider, each following a signal its `onValueChange` sets, as an app
//! writes them: tests/controls_window.rs drives them with scripted keys and drags in a real window.
#![allow(non_snake_case)]
use tarve::prelude::*;

fn App() -> impl View {
    let choice = signal(String::from("alpha"));
    let tab = signal(String::from("one"));
    let level = signal(5.0);
    view! {
        <Window title="Controls" width={480} height={360}>
        <Column style={{ padding: 20, gap: 16 }}>
            <RadioGroup
                value={move || choice.get()}
                onValueChange={move |next| choice.set(next)}
                options={[{ value: "alpha", label: "Alpha" }, { value: "beta", label: "Beta" }, { value: "gamma", label: "Gamma" }]}
            />
            <Tabs
                value={move || tab.get()}
                onValueChange={move |next| tab.set(next)}
                items={[{ value: "one", label: "One", content: <Text>"first"</Text> }, { value: "two", label: "Two", content: <Text>"second"</Text> }, { value: "three", label: "Three", content: <Text>"third"</Text> }]}
            />
            <Slider label="Level" value={level} min={0} max={10} step={1} onValueChange={move |next: f64| level.set(next)} />
        </Column>
        </Window>
    }
}

fn main() {
    tarve::run(App);
}
