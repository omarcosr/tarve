// No console window beside the release app; a debug build keeps it for println! and panics.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(non_snake_case)]
use tarve::prelude::*;

fn App() -> impl View {
    let count = signal(0);

    view! {
        <Window title="__APP_TITLE__">
            <div style="padding: 20px">
                <Text>{move || count.get()}</Text>

                <Button onClick={move |_| count.update(|v| *v += 1)}>
                    "Incrementar"
                </Button>
            </div>
        </Window>
    }
}

fn main() {
    tarve::run(App);
}
