// The second Rust app scripts/link-order.ts runs up to its first frame, after the rust template's
// counter: an image, an input and a list. __PHOTO__ is examples/assets/studio.png.
#![allow(non_snake_case)]
use tarve::prelude::*;

fn App() -> impl View {
    let text = signal(String::new());
    let items: Vec<u32> = (0..30).collect();
    view! {
        <Window title="Screen">
            <Column style={{ padding: 20, gap: 12 }}>
                <Row style={{ gap: 12 }}>
                    <Image src="__PHOTO__" width={96} height={96} fit="cover" />
                    <Input ariaLabel="Name" value={move || text.get()} onChange={move |next: String| text.set(next)} />
                </Row>
                <ScrollArea style={{ height: 240 }}>
                    <Column>
                        <For each={move || items.clone()} key={|i: &u32| *i}>{|i: u32| view! { <Text>{format!("row {i}")}</Text> }}</For>
                    </Column>
                </ScrollArea>
            </Column>
        </Window>
    }
}

fn main() {
    tarve::run(App);
}
