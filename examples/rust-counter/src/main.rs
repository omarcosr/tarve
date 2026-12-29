#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(non_snake_case)]
use tarve::prelude::*;

fn App() -> impl View {
    let count = signal(0);

    view! {
        <div style="padding: 20px">
            <Text>{move || count.get()}</Text>

            <Button onClick={move |_| count.update(|v| *v += 1)}>
                "Incrementar"
            </Button>
        </div>
    }
}

fn main() {
    tarve::run(App);
}
