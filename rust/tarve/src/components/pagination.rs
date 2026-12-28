//! `<Pagination page pageCount siblingCount disabled onPageChange>` (packages/core/src/
//! extra-controls.ts): previous and next buttons around the first, the last and the pages within
//! `siblingCount` of the current one, an ellipsis for each gap. The app holds `page` and changes
//! it from `onPageChange`. `disabled` is the buttons', not the row's.
use super::part_ids::PartIds;
use super::sheet::{app_id, with_id};
use super::{Button, Text};
use crate::dom::kind::Kind;
use crate::dom::Node;
use crate::elements::attrs::take_disabled;
use crate::elements::{ElementProps, tag};
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::{computed, untrack};
use crate::style::{Style, StyleKey, StyleValue};
use crate::surface::props;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_style::{Shared, Sides};

/// What a Pagination's builder holds beside its element.
#[derive(Default)]
pub struct PaginationState {
    page: Option<Prop<i32>>,
    page_count: Option<Prop<i32>>,
    sibling_count: Option<Prop<i32>>,
    on_page_change: Option<Callback<i32>>,
}

static LOOK: LazyLock<Style> =
    LazyLock::new(|| Style::new().with(StyleKey::Direction, "row").with(StyleKey::Align, "center").with(StyleKey::Gap, 4));

static BUTTON: LazyLock<Style> = LazyLock::new(|| {
    let padding = Sides { left: Some(8.into()), right: Some(8.into()), ..Sides::default() };
    Style::new().with(StyleKey::MinWidth, 34).with(StyleKey::Padding, StyleValue::Sides(Shared::new(padding)))
});

static ELLIPSIS: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Width, 24).with(StyleKey::TextAlign, "center"));

tag!(
    PaginationTag,
    "Pagination",
    Kind { defaults: Some(|_| LOOK.clone()), ..Kind::block("Pagination", "row") },
    [OWN],
    state = PaginationState
);

pub type PaginationProps = ElementProps<PaginationTag>;

props! {
    impl ElementProps<PaginationTag> => OWN {
        /// The current page, from 1.
        pub fn page(mut self, page: impl IntoProp<Prop<i32>>) -> Self {
            self.state.page = Some(page.into_prop());
            self
        }

        pub fn pageCount(mut self, count: impl IntoProp<Prop<i32>>) -> Self {
            self.state.page_count = Some(count.into_prop());
            self
        }

        /// Pages shown each side of the current one (1).
        pub fn siblingCount(mut self, count: impl IntoProp<Prop<i32>>) -> Self {
            self.state.sibling_count = Some(count.into_prop());
            self
        }

        /// A button asked for this page.
        pub fn onPageChange(mut self, f: impl Fn(i32) + 'static) -> Self {
            self.state.on_page_change = Some(Callback::new(f));
            self
        }

        /// It shows its buttons: children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

/// A page, or a gap between two.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Slot {
    Page(i32),
    Ellipsis,
}

/// The first and last page and those within `siblings` of `page`, in order, a gap where pages are
/// left out (extra-controls.ts `paginationRange`).
fn range(page: i32, count: i32, siblings: i32) -> Vec<Slot> {
    let mut wanted = vec![1, count];
    wanted.extend((page - siblings..=page + siblings).filter(|value| (1..=count).contains(value)));
    wanted.sort_unstable();
    wanted.dedup();
    let mut slots = Vec::with_capacity(wanted.len() * 2);
    for (index, value) in wanted.iter().enumerate() {
        if index > 0 && value - wanted[index - 1] > 1 {
            slots.push(Slot::Ellipsis);
        }
        slots.push(Slot::Page(*value));
    }
    slots
}

type Shown = (i32, i32, Vec<Slot>);

/// The page, the count and the slots shown, checked as TSX checks them.
fn numbers(page: i32, count: i32, siblings: i32) -> Rc<Shown> {
    assert!(count >= 1, "Pagination pageCount must be a positive integer");
    assert!((1..=count).contains(&page), "Pagination page must be within pageCount");
    assert!(siblings >= 0, "Pagination siblingCount must be a non-negative integer");
    Rc::new((page, count, range(page, count, siblings)))
}

/// What a control in the row stands for: TSX's children have no keys, so each keeps its node
/// while the pages change (the previous and next buttons, a page's button by how many come before
/// it, a gap by the same), following what it stands for now.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Previous,
    Page(i32),
    /// The gap with this many before it.
    Gap(usize),
    Next,
}

impl Place {
    fn suffix(self) -> String {
        match self {
            Self::Previous => "previous".into(),
            Self::Page(value) => format!("page-{value}"),
            Self::Gap(index) => format!("ellipsis-{index}"),
            Self::Next => "next".into(),
        }
    }

    fn label(self) -> String {
        match self {
            Self::Previous => "‹".into(),
            Self::Page(value) => value.to_string(),
            Self::Gap(_) => "…".into(),
            Self::Next => "›".into(),
        }
    }
}

/// Whether each slot shown is a gap (else a page).
fn shape(shown: &Shown) -> Vec<bool> {
    shown.2.iter().map(|slot| *slot == Slot::Ellipsis).collect()
}

/// The page of the `nth` page button.
fn nth_page(shown: &Shown, nth: usize) -> i32 {
    shown.2.iter().filter_map(|slot| if let Slot::Page(value) = slot { Some(*value) } else { None }).nth(nth).unwrap_or_default()
}

/// `{id}-{suffix}` of what `place` stands for, while the component has an `id`.
fn place_id(ids: &PartIds, place: &Prop<Place>) -> Option<Prop<String>> {
    let base = ids.own_part(str::to_string)?;
    Some(match (base, place.clone()) {
        (Prop::Static(base), Prop::Static(place)) => Prop::Static(format!("{base}-{}", place.suffix())),
        (base, place) => Prop::maybe(move || base.present().map(|base| format!("{base}-{}", place.get().suffix()))),
    })
}

#[allow(non_snake_case)]
pub fn Pagination(props: PaginationProps) -> Node {
    props.render(|root, state| {
        let PaginationState { page, page_count, sibling_count, on_page_change } = state;
        // `disabled` belongs to the buttons: the row stays enabled.
        let (ids, disabled) = (app_id(root.key()), take_disabled(root.key()).with_default(false));
        let page = Prop::given_or(page, 1);
        let page_count = Prop::given_or(page_count, 1);
        let sibling_count = Prop::given_or(sibling_count, 1);
        let (shown, places) = if page.is_dynamic() || page_count.is_dynamic() || sibling_count.is_dynamic() {
            let shown = computed(move || numbers(page.get(), page_count.get(), sibling_count.get()));
            let places = computed(move || shape(&shown.get()));
            (Prop::Dynamic(Rc::new(move || shown.get())), Prop::Dynamic(Rc::new(move || places.get())))
        } else {
            let shown = numbers(page.get(), page_count.get(), sibling_count.get());
            let places = shape(&shown);
            (Prop::Static(shown), Prop::Static(places))
        };
        // A control is built again only when the slots' shape gives it no place any more. With an
        // `id`, a page's button is its page's (`{id}-page-{n}` names its node, which native keeps by
        // it).
        let named = ids.own_part(str::to_string).is_some();
        root.children(move || {
            let control = |place: Prop<Place>, key: String| {
                let id = place_id(&ids, &place);
                if let Prop::Static(gap @ Place::Gap(_)) = place {
                    return create(Text, move |p| {
                        with_id(p.key(key), id).size(13).color("var(--muted-foreground)").style(ELLIPSIS.clone()).children(move || gap.label())
                    });
                }
                let variant = shown.clone().zip(place.clone()).map(|(shown, place)| {
                    match place {
                        Place::Page(value) if value == shown.0 => "default",
                        Place::Page(_) => "ghost",
                        _ => "outline",
                    }
                    .to_string()
                });
                let off = disabled.clone().zip(shown.clone().zip(place.clone())).map(|(off, (shown, place))| {
                    off || match place {
                        Place::Previous => shown.0 == 1,
                        Place::Next => shown.0 == shown.1,
                        _ => false,
                    }
                });
                let (on_page_change, now, label) = (on_page_change.clone(), shown.clone().zip(place.clone()), place);
                create(Button, move |p| {
                    with_id(p.key(key), id)
                        .variant(variant)
                        .size("sm")
                        .disabled(off)
                        .onClick(move |_| {
                            let (shown, place) = untrack(|| now.get());
                            let to = match place {
                                Place::Previous => shown.0 - 1,
                                Place::Next => shown.0 + 1,
                                Place::Page(value) => value,
                                Place::Gap(_) => return,
                            };
                            if let Some(on_page_change) = &on_page_change {
                                on_page_change.call(to);
                            }
                        })
                        .style(BUTTON.clone())
                        .children(move || move || label.get().label())
                })
            };
            let (mut pages, mut gaps) = (0, 0);
            let mut nodes = vec![control(Prop::Static(Place::Previous), String::from("previous"))];
            for gap in places.get() {
                nodes.push(if gap {
                    gaps += 1;
                    control(Prop::Static(Place::Gap(gaps - 1)), format!("gap-{}", gaps - 1))
                } else if named {
                    let value = nth_page(&shown.get(), pages);
                    pages += 1;
                    control(Prop::Static(Place::Page(value)), format!("page-{value}"))
                } else {
                    let nth = pages;
                    pages += 1;
                    control(shown.clone().map(move |shown| Place::Page(nth_page(&shown, nth))), format!("{nth}"))
                });
            }
            nodes.push(control(Prop::Static(Place::Next), String::from("next")));
            nodes
        });
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use super::{Slot, range};
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn the_range_keeps_the_ends_and_the_siblings() {
        use Slot::{Ellipsis as E, Page as P};
        assert_eq!(range(5, 10, 1), [P(1), E, P(4), P(5), P(6), E, P(10)]);
        assert_eq!(range(1, 5, 1), [P(1), P(2), E, P(5)]);
        assert_eq!(range(2, 3, 0), [P(1), P(2), P(3)]);
        assert_eq!(range(1, 1, 2), [P(1)]);
    }

    #[test]
    fn a_page_button_asks_for_its_page() {
        let mut view = Headless::new(
            || {
                let page = signal(1);
                view! { <Pagination id="pg" page={page} pageCount={5} onPageChange={move |next| page.set(next)} /> }
            },
            None,
        );
        let row = |view: &mut Headless| view.document()["root"]["children"][0].clone();
        // ‹ 1 2 … 5 ›
        assert_eq!(row(&mut view)["children"].as_array().map(Vec::len), Some(6));
        assert_eq!(row(&mut view)["children"][0]["disabled"], true);
        view.fire(&[0, 5], "onClick", &[]).unwrap();
        let row = row(&mut view);
        assert_ne!(row["children"][0]["disabled"], true);
        assert_eq!(row["children"][2]["id"], "pg-page-2");
        assert_eq!(row["children"][1]["style"]["background"], "#00000000");
        assert_ne!(row["children"][2]["style"]["background"], "#00000000");
    }

    #[test]
    fn its_buttons_keep_their_places_as_the_pages_change() {
        let mut view = Headless::new(
            || {
                let page = signal(5);
                view! { <Pagination page={page} pageCount={10} onPageChange={move |next| page.set(next)} /> }
            },
            None,
        );
        let labels = |view: &mut Headless| {
            let row = view.document()["root"]["children"][0].clone();
            let children = row["children"].as_array().cloned().unwrap_or_default();
            children.iter().map(|child| format!("{}{}", child["children"][0]["text"].as_str().unwrap_or(""), child["text"].as_str().unwrap_or(""))).collect::<Vec<_>>()
        };
        assert_eq!(labels(&mut view), ["‹", "1", "…", "4", "5", "6", "…", "10", "›"]);
        let _ = view.commands();
        view.fire(&[0, 0], "onClick", &[]).unwrap();
        assert_eq!(labels(&mut view), ["‹", "1", "…", "3", "4", "5", "…", "10", "›"]);
        let commands = view.commands();
        assert!(
            commands.iter().all(|command| !matches!(command, tarve_native::host::Command::Mutate { .. })),
            "each button stays in its place, its label and look following: {commands:?}"
        );
    }

    #[test]
    fn every_page_follows_from_every_other_as_a_fresh_render_shows_it() {
        use crate::components::sheet::assert_follows;
        for (from, to) in (1..=9).flat_map(|from| (1..=9).map(move |to| (from, to))).filter(|(from, to)| from != to) {
            assert_follows(from, to, |page| view! { <Pagination id="pg" page={page} pageCount={9} /> });
            assert_follows(from, to, |page| view! { <Pagination page={page} pageCount={9} /> });
        }
    }

    #[test]
    fn its_props_follow_signals() {
        use crate::components::sheet::assert_follows;
        assert_follows(1, 4, |page| view! { <Pagination id="pg" page={page} pageCount={9} /> });
        assert_follows(3, 9, |count| view! { <Pagination id="pg" page={2} pageCount={count} /> });
        assert_follows(0, 2, |siblings| view! { <Pagination id="pg" page={5} pageCount={9} siblingCount={siblings} /> });
        assert_follows(false, true, |disabled| view! { <Pagination id="pg" page={2} pageCount={5} disabled={disabled} /> });
    }
    #[test]
    #[should_panic(expected = "Pagination page must be within pageCount")]
    fn a_page_past_the_count_is_refused() {
        Headless::new(|| view! { <Pagination page={6} pageCount={5} /> }, None);
    }
}
