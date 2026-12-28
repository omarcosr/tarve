//! A field's value sent as the app's answer to the user's edits carries native's count of them
//! (`TextValue::edits` back as `seen_edits`), so that native keeps what was typed after the edit
//! the app answered; a value of the app's own (a reset) carries none and wins.
use super::*;
use crate::testing::Headless;
use tarve_native::host::{Command, TreeMutation};

fn change(id: &str, value: &str, edits: u32) -> Event {
    Event::Change(TextValue {
        id: id.into(),
        value: value.into(),
        edits: Some(edits),
    })
}

/// The value and count the node `id` was sent with in `commands`, if it was.
fn sent(commands: &[Command], id: &str) -> Option<(Option<String>, Option<u32>)> {
    let found = |node: &tarve_native::host::Node| {
        (node.id == id).then(|| (node.extra().value.clone(), node.extra().seen_edits))
    };
    commands.iter().find_map(|command| match command {
        Command::Patch { nodes } => nodes.iter().find_map(found),
        Command::Mutate { mutations } => mutations.iter().find_map(|mutation| match mutation {
            TreeMutation::Patch { node } => found(node),
            _ => None,
        }),
        _ => None,
    })
}

#[test]
fn an_answer_to_an_edit_carries_its_count_and_a_reset_none() {
    let mut app = Headless::new(
        || {
            let text = signal(String::new());
            view! { <Column>
                <Input id="field" value={move || text.get()} onChange={move |next: String| text.set(next.to_uppercase())} />
                <Button id="reset" onClick={move |_| text.set(String::new())}>"Reset"</Button>
            </Column> }
        },
        None,
    );
    app.commands();
    app.send(change("field", "abc", 3), false);
    assert_eq!(
        sent(&app.commands(), "field"),
        Some((Some("ABC".into()), Some(3))),
        "the answer to edit 3"
    );
    app.send(change("field", "ABCd", 4), false);
    assert_eq!(
        sent(&app.commands(), "field"),
        Some((Some("ABCD".into()), Some(4)))
    );
    app.send(Event::Click(Click::of("reset")), true);
    assert_eq!(
        sent(&app.commands(), "field"),
        Some((Some(String::new()), None)),
        "the app's own value wins"
    );
}

#[test]
fn a_refusal_and_a_value_sent_again_carry_the_count_seen() {
    let mut app = Headless::new(
        || {
            let typed = signal(false);
            let text = signal(String::new());
            view! { <Column>
                <Input id="fixed" value="fixed" onChange={|_| {}} />
                <Input id="field" value={move || text.get()} placeholder={move || if typed.get() { "typed" } else { "empty" }.to_string()}
                    onChange={move |next: String| { text.set(next); typed.set(true); }} />
            </Column> }
        },
        None,
    );
    app.commands();
    app.send(change("fixed", "fixedx", 1), false);
    assert_eq!(
        sent(&app.commands(), "fixed"),
        Some((Some("fixed".into()), Some(1)))
    );
    // Taken as typed, but its placeholder changes: the node goes again with the value native shows.
    app.send(change("field", "ab", 2), false);
    assert_eq!(
        sent(&app.commands(), "field"),
        Some((Some("ab".into()), Some(2)))
    );
}

#[test]
fn otp_and_combobox_fields_answer_with_the_count() {
    let mut app = Headless::new(
        || {
            let code = signal(String::new());
            let (open, query) = (signal(true), signal(String::new()));
            view! { <Column>
                <InputOTP id="otp" value={move || code.get()} length={4.0} onValueChange={move |next: String| code.set(next)} />
                <Combobox id="c" open={open} query={query} options={[{ value: "apple", label: "Apple" }]}
                    onOpenChange={move |next| open.set(next)} onQueryChange={move |next: String| query.set(next.to_uppercase())} />
            </Column> }
        },
        None,
    );
    app.commands();
    app.send(change("otp-input", "12a3", 4), false);
    assert_eq!(
        sent(&app.commands(), "otp-input"),
        Some((Some("123".into()), Some(4))),
        "the letter the pattern refuses goes"
    );
    app.send(change("c-input", "ap", 2), false);
    assert_eq!(
        sent(&app.commands(), "c-input"),
        Some((Some("AP".into()), Some(2)))
    );
}
