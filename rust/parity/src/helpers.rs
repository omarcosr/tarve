//! rust/parity/fixtures/helpers.tsx in Rust: components fixtures render that are not part of the
//! runtime, named the same on both sides.

use tarve::prelude::*;

/// A component with an instance and a prop.
#[component]
pub fn Labeled(label: String) -> impl View {
    view! { <Text>{label}</Text> }
}

/// A button counting its presses in a signal of its own instance (the event check's rows).
#[component]
pub fn Counter() -> impl View {
    let count = signal(0);
    view! { <Button onClick={move |_| count.update(|count| *count += 1)}>{move || format!("count {}", count.get())}</Button> }
}

/// An item's row as an app's component with props (the event check's keyed rows): an input
/// renaming it, a Counter and an uncontrolled checkbox.
#[component]
pub fn TodoItem(name: String, onRename: Callback<String>) -> impl View {
    view! { <Row><Input value={name} onChange={move |next: String| onRename.call(next)} onFocus={move || {}} onBlur={move || {}} /><Counter /><input type="checkbox" defaultChecked={false} /></Row> }
}

/// Fails while rendering ("boom"): what an ErrorBoundary catches.
#[component]
#[expect(unreachable_code, reason = "its view only gives the function its type")]
pub fn Thrower() -> impl View {
    panic!("boom");
    view! { <></> }
}
