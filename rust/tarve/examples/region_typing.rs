//! Typing into a field whose row is built again on each keystroke (its item holds the text), in a
//! real window (tests/region_typing.rs focuses it with a scripted click and types with posted
//! WM_CHAR): the rows' region runs again for each letter, and the field keeps its native node, so
//! its focus and caret stay. Each value, focus and blur the field reports is appended to
//! TARVE_REGION_TYPING_OUT, one per line.
#![allow(non_snake_case)]
use tarve::prelude::*;

fn record(line: &str) {
    use std::io::Write;
    if let Ok(path) = std::env::var("TARVE_REGION_TYPING_OUT")
        && let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
    {
        let _ = writeln!(file, "{line}");
    }
}

fn App() -> impl View {
    let items = signal(vec![String::new(), String::from("second")]);
    view! {
        <Window title="Region typing" width={480} height={240}>
        <Column style={{ padding: 20, gap: 12 }}>
            {move || items.get().into_iter().enumerate().map(|(index, text)| {
                let letters = format!("{} letters", text.chars().count());
                view! {
                    <Row style={{ gap: 8 }}>
                        <Text>{letters}</Text>
                        <Input ariaLabel={format!("Item {index}")} value={text}
                            onFocus={move || record("focus")}
                            onBlur={move || record("blur")}
                            onChange={move |next: String| {
                                record(&format!("value:{next}"));
                                items.update(|items| items[index] = next);
                            }} />
                    </Row>
                }
            }).collect::<Vec<_>>()}
        </Column>
        </Window>
    }
}

fn main() {
    tarve::run(App);
}
