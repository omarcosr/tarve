//! `<Attachment name size status progress leading removeLabel onRemove>`
//! (packages/core/src/chat-controls.ts): a file in a message or a composer: a card holding what
//! leads it, its name and size, a remove button (with `onRemove`), and its upload's progress while
//! `uploading` or "Upload failed" on `error` (its border red). Its parts' ids follow its own
//! (`<id>-remove`, `<id>-progress`, `<id>-error`).
use super::checkbox::{prop_text, when};
use super::part_ids::part_ids;
use super::{Button, Column, Progress, Row, Text};
use crate::dom::attr::AttrDef;
use crate::dom::kind::Kind;
use crate::dom::{D_STYLE, El, Node};
use crate::elements::{ElementProps, tag};
use crate::props::{IntoProp, Prop, create};
use crate::reactive::computed;
use crate::style::{Style, StyleKey, tokens};
use crate::surface::props;
use crate::view::View;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;

/// What an Attachment's builder holds beside its element.
#[derive(Default)]
pub struct AttachmentState {
    name: Option<Prop<String>>,
    size: Option<Prop<String>>,
    status: Option<Prop<String>>,
    progress: Option<Prop<f64>>,
    leading: Option<Node>,
    remove_label: Option<Prop<String>>,
    on_remove: Option<Rc<dyn Fn()>>,
}

static STATUS: AttrDef = AttrDef { name: "status", apply: |_, _| {} };

fn card(error: bool) -> Style {
    Style::new()
        .with(StyleKey::Direction, "column")
        .with(StyleKey::Gap, 6)
        .with(StyleKey::MinWidth, 180)
        .with(StyleKey::Padding, 10)
        .with(StyleKey::Background, ThemeColor::Card)
        .with(StyleKey::BorderWidth, 1)
        .with(StyleKey::BorderColor, if error { ThemeColor::Destructive } else { ThemeColor::Border })
        .with(StyleKey::Radius, tokens::RADIUS_MD)
}

static CARD: LazyLock<Style> = LazyLock::new(|| card(false));
static FAILED: LazyLock<Style> = LazyLock::new(|| card(true));

fn look(el: &El) -> Style {
    if el.attr(STATUS.name).is_some_and(|value| value.as_text() == "error") { FAILED.clone() } else { CARD.clone() }
}

tag!(AttachmentTag, "Attachment", Kind { defaults: Some(look), ..Kind::block("Attachment", "column") }, [OWN], state = AttachmentState);

pub type AttachmentProps = ElementProps<AttachmentTag>;

/// `progress` as a percentage, refused outside 0–100.
fn checked_progress(progress: f64) -> f64 {
    assert!(progress.is_finite() && (0.0..=100.0).contains(&progress), "tarve: Attachment progress must be between 0 and 100");
    progress
}

props! {
    impl ElementProps<AttachmentTag> => OWN {
        /// The file's name.
        pub fn name(mut self, name: impl IntoProp<Prop<String>>) -> Self {
            self.state.name = Some(name.into_prop());
            self
        }

        /// Its size as shown (`"2 MB"`); with none (or `""`), no size line.
        pub fn size(mut self, size: impl IntoProp<Prop<String>>) -> Self {
            self.state.size = Some(size.into_prop());
            self
        }

        /// `ready` (by default), `uploading` (its progress shows) or `error`.
        ["ready", "uploading", "error"]
        pub fn status(mut self, status: impl IntoProp<Prop<String>>) -> Self {
            let status = status.into_prop();
            self.element().attr_marking(&STATUS, status.clone(), D_STYLE);
            self.state.status = Some(status);
            self
        }

        /// How far its upload is, 0 to 100.
        pub fn progress(mut self, progress: impl IntoProp<Prop<f64>>) -> Self {
            let progress = super::checkbox::checked(progress.into_prop(), |progress| {
                checked_progress(*progress);
            });
            self.state.progress = Some(progress);
            self
        }

        /// What leads it (an icon, a thumbnail); a closure is built again each time what it reads
        /// changes.
        pub fn leading(mut self, leading: impl View) -> Self {
            self.state.leading = Some(leading.into_node());
            self
        }

        /// The remove button's text ("Remove").
        pub fn removeLabel(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.remove_label = Some(label.into_prop());
            self
        }

        /// A press on its remove button, which shows only with this.
        pub fn onRemove(mut self, f: impl Fn() + 'static) -> Self {
            self.state.on_remove = Some(Rc::new(f));
            self
        }

        /// What it holds is its own: children go nowhere, as in TSX.
        pub fn children<V: View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn Attachment(props: AttachmentProps) -> Node {
    props.render(|root, state| {
        let AttachmentState { name, size, status, progress, leading, remove_label, on_remove } = state;
        let name = Prop::given_or(name, String::new());
        let size = Prop::given_or(size, String::new());
        let status = Prop::given_or(status, "ready".to_string());
        let status = computed(move || status.get());
        let progress = Prop::given_or(progress, 0.0);
        let part = part_ids(&root);
        let details = {
            let name = name.clone();
            create(Column, move |p| {
                p.gap(2).style(Style::new().with(StyleKey::Shrink, 1).with(StyleKey::MinWidth, 0)).children(move || {
                    let ink = move || {
                        match status.get().as_str() {
                            "error" => "var(--destructive)",
                            "uploading" => "var(--muted-foreground)",
                            _ => "var(--foreground)",
                        }
                        .to_string()
                    };
                    let name = create(Text, move |p| p.weight(500).color(ink).children(move || prop_text(name)));
                    let shown = size.clone().map(|size| !size.is_empty());
                    let size = when(shown, move || {
                        let size = size.clone();
                        create(Text, move |p| p.size(11).color("var(--muted-foreground)").children(move || prop_text(size)))
                    });
                    (name, size)
                })
            })
        };
        let remove = on_remove.map(|on_remove| {
            let id = part("remove");
            let label = Prop::given_or(remove_label, "Remove".to_string());
            create(Button, move |p| {
                let p = match id {
                    Some(id) => p.id(id),
                    None => p,
                };
                p.variant("ghost").size("sm").onClick(move |_| on_remove()).children(move || prop_text(label))
            })
        });
        let top = create(Row, move |p| p.gap(8).justify("between").children(move || (leading, details, remove)));
        let (progress_id, error_id) = (part("progress"), part("error"));
        let state = move || match status.get().as_str() {
            "uploading" => {
                let (id, name, progress) = (progress_id.clone(), name.clone(), progress.clone());
                Some(create(Progress, move |p| {
                    let p = match id {
                        Some(id) => p.id(id),
                        None => p,
                    };
                    let label = name.map(|name| format!("{name} upload progress"));
                    p.value(progress).max(100).label(label)
                }))
            }
            "error" => {
                let id = error_id.clone();
                Some(create(Text, move |p| {
                    let p = match id {
                        Some(id) => p.id(id),
                        None => p,
                    };
                    p.size(11).color("var(--destructive-text)").children(|| "Upload failed")
                }))
            }
            _ => None,
        };
        root.children((top, state));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use super::super::checkbox::tests::{find, follows};
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn each_prop_follows_its_value() {
        let text = |a: &str, b: &str| (a.to_string(), b.to_string());
        let (a, b) = text("a.pdf", "b.pdf");
        follows(a, b, |name: Prop<String>| view! { <Attachment id="f" name={name} status="uploading" /> });
        follows(String::from("f"), String::from("g"), |id: Prop<String>| view! { <Attachment id={id} name="a.pdf" status="uploading" onRemove={move || {}} /> });
        for (a, b) in [("", "2 MB"), ("2 MB", "3 MB"), ("2 MB", "")] {
            let (a, b) = text(a, b);
            follows(a, b, |size: Prop<String>| view! { <Attachment name="a.pdf" size={size} /> });
        }
        for (a, b) in [("error", "ready"), ("ready", "uploading"), ("uploading", "error")] {
            let (a, b) = text(a, b);
            follows(a, b, |status: Prop<String>| view! { <Attachment id="f" name="a.pdf" status={status} /> });
        }
        follows(20.0, 60.0, |progress: Prop<f64>| view! { <Attachment name="a.pdf" status="uploading" progress={progress} /> });
        let (a, b) = text("Remove", "Drop");
        follows(a, b, |label: Prop<String>| view! { <Attachment name="a.pdf" removeLabel={label} onRemove={move || {}} /> });
        follows(2, 3, |leading: Prop<i32>| match leading {
            Prop::Static(leading) => view! { <Attachment name="a.pdf" leading={leading} /> }.into_node(),
            Prop::Dynamic(read) => view! { <Attachment name="a.pdf" leading={move || read()} /> }.into_node(),
        });
    }

    #[test]
    fn its_status_shows_progress_or_the_failure() {
        let slot = std::rc::Rc::new(std::cell::Cell::new(None));
        let handle = slot.clone();
        let removed = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = removed.clone();
        let mut app = Headless::new(
            move || {
                let status = signal(String::from("uploading"));
                handle.set(Some(status));
                view! { <Attachment id="file" name="a.pdf" size="2 MB" status={move || status.get()} progress={40} onRemove={move || seen.set(true)} /> }
            },
            None,
        );
        let document = app.document();
        let progress = find(&document["root"], "file-progress").unwrap();
        assert_eq!(progress["control"]["value"], 40.0);
        assert_eq!(progress["control"]["label"], "a.pdf upload progress");
        assert!(find(&document["root"], "file-remove").is_some());
        let border = find(&document["root"], "file").unwrap()["style"]["borderColor"].clone();
        slot.get().unwrap().set("error".to_string());
        app.advance(std::time::Duration::ZERO);
        let document = app.document();
        assert!(find(&document["root"], "file-progress").is_none());
        assert_eq!(find(&document["root"], "file-error").unwrap()["text"], "Upload failed");
        assert_ne!(find(&document["root"], "file").unwrap()["style"]["borderColor"], border, "the border turns red");
        app.fire(&[0, 0, 1], "onClick", &[]).unwrap();
        assert!(removed.get());
    }

    #[test]
    #[should_panic(expected = "between 0 and 100")]
    fn progress_beyond_100_is_refused() {
        let _app = Headless::new(|| view! { <Attachment name="a.pdf" progress={140} /> }, None);
    }
}
