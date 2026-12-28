//! Commands native refuses, in a real window (tests/refusal.rs drives it). Once the field holds
//! "abc", the app sends a command the bridge's checks refuse at once (a node without an id), then,
//! behind its own back, a patch native takes (the label then says "changed behind") and a removal
//! of a node that does not exist, which the window refuses on its thread. Each refusal goes to
//! `on_error` (printed to stderr) and the app goes on; the refused batch has the window's tree sent
//! whole, so the label shows the app's text again, while the field keeps focus and what was typed
//! and the list keeps its scroll.
use tarve::host::{Command, Node, NodeStyle, TreeMutation};
use tarve::prelude::*;

fn mutate(mutation: TreeMutation) {
    tarve::send(Command::Mutate {
        mutations: vec![mutation],
    });
}

fn main() {
    tarve::App::new(|| {
        let text = signal(String::new());
        view! {
            <Window title="Refusal" width={480} height={320}>
            <Column style={{ padding: 20, gap: 12 }}>
                <Text id="label">"the app's text"</Text>
                <Input id="field" value={move || text.get()} onChange={move |next: String| {
                    if next == "abc" {
                        mutate(TreeMutation::Create { node: Box::new(Node::blank(String::new(), "text", NodeStyle::default())) });
                        let mut node = Node::blank("label".into(), "text", NodeStyle::default());
                        node.text = "changed behind".into();
                        mutate(TreeMutation::Patch { node: Box::new(node) });
                        mutate(TreeMutation::Remove { id: "no-such-node".into() });
                    }
                    text.set(next);
                }} />
                <ScrollArea id="list" style={{ height: 120 }}>
                    {(0..60).map(|i| view! { <Text>{format!("line {i}")}</Text> }).collect::<Vec<_>>()}
                </ScrollArea>
            </Column>
            </Window>
        }
    })
    .on_error(|error| eprintln!("reported: {}", error.message))
    .run();
}
