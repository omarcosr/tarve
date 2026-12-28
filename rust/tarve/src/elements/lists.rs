//! HTML lists (html-elements.ts `expandHtml`): `<ul>` and `<ol>` are columns indented 40px on the
//! inline-start side, each `<li>` a row of its marker (a bullet, or its number from `start`) hung
//! in that indent beside its content; `<dl>` a column of terms (`<dt>`) and definitions (`<dd>`,
//! indented 40px). A list item's, term's and definition's runs of text and phrasing elements are
//! one text each (`flow`).
//!
//! A `<li>` stands in a fragment of its own until a list arranges it (`Kind::arrange`, on its first
//! compile and each time a region under it runs): the fragment becomes the row of the item's marker
//! and the item, in place, so a region holding it keeps it and moves it whole. Overflow that scrolls
//! makes a list, a term, a definition or an item outside a list the scroll area around it
//! (`scroll_area`); an item its list lays out takes its overflow as it is.
use super::Html;
use super::html_global::{block_node, dir_style, flow, own_dir};
use super::scroll_area::{block_style, box_finish, scroll_box};
use crate::components::TextTag;
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{D_CHILDREN, D_PROPS, D_STYLE, Dom, El, ElKind, Element, Key, Node};
use crate::elements::{ElementProps, Tag, attrs, tag};
use crate::props::{IntoProp, Prop};
use crate::reactive::effect;
use crate::style::{Style, StyleKey, StyleValue};
use crate::surface::props;
use crate::view::View;
use std::sync::LazyLock;
use tarve_native::host::Node as NativeNode;
use tarve_style::{Shared, Sides};

static COLUMN: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Direction, "column"));
static ITEM: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Flex, 1).with(StyleKey::Direction, "column"));
static ROW: LazyLock<Style> =
    LazyLock::new(|| Style::new().with(StyleKey::Direction, "row").with(StyleKey::Align, "start").with(StyleKey::Width, "100%"));
static MARKER: LazyLock<Style> =
    LazyLock::new(|| Style::new().with(StyleKey::Position, "absolute").with(StyleKey::Width, 34).with(StyleKey::Align, "end"));

/// Whether `el` lays out right to left: its own style says so, or the font its parent passes down.
fn rtl(dom: &Dom, el: &El, style: &Style) -> bool {
    if let Some(direction) = crate::style::text(style, StyleKey::TextDirection) {
        return direction == "rtl";
    }
    let mut at = el.parent;
    while let Some(key) = at {
        let Some(ancestor) = dom.get(key) else {
            return false;
        };
        if let Some(compiled) = &ancestor.compiled {
            return compiled.font().text(StyleKey::TextDirection) == Some("rtl");
        }
        at = ancestor.parent;
    }
    false
}

/// `style` over a 40px padding on the inline-start side (`style::under`: one it sets replaces it).
fn indent(dom: &Dom, el: &El, mut style: Style) -> Style {
    let side = Some(StyleValue::from(40));
    let sides = if rtl(dom, el, &style) { Sides { right: side, ..Sides::default() } } else { Sides { left: side, ..Sides::default() } };
    let indent = StyleValue::Sides(Shared::new(sides));
    match style.get(StyleKey::Padding) {
        None => {
            style.set(StyleKey::Padding, indent);
            style
        }
        Some(StyleValue::Sides(_)) => crate::style::under(&Style::new().with(StyleKey::Padding, indent), style, &el.own_style()),
        Some(_) => style,
    }
}

/// A marker hangs 40px out on the inline-start side of its item.
fn hang(dom: &Dom, el: &El, mut style: Style) -> Style {
    let side = if rtl(dom, el, &style) { StyleKey::Right } else { StyleKey::Left };
    style.set(side, -40);
    style
}

fn block_finish(_: &Dom, el: &El, node: &mut NativeNode, _: &mut Style) {
    block_node(el, node);
}

/// A list item of a list: the row holding its marker takes its `inert`.
fn item_finish(_: &Dom, el: &El, node: &mut NativeNode, _: &mut Style) {
    block_node(el, node);
    if el.attr(IN_LIST.name).is_some() {
        node.inert = false;
    }
}

fn inert(el: &El) -> bool {
    el.attr(attrs::INERT.name).is_some_and(AttrValue::as_bool)
}

/// The row of an item's marker takes the item's `inert`.
fn row_finish(dom: &Dom, el: &El, node: &mut NativeNode, _: &mut Style) {
    node.inert = el.children.last().and_then(|item| dom.get(*item)).is_some_and(inert);
}

/// It is an item of a `<ul>` or `<ol>`: the content beside its marker.
static IN_LIST: AttrDef = AttrDef { name: "listItem", apply: |_, _| {} };
/// The number an ordered list's first item counts from.
static START: AttrDef = AttrDef { name: "start", apply: |_, _| {} };

fn item_look(el: &El) -> Style {
    if el.attr(IN_LIST.name).is_some() { ITEM.clone() } else { dir_style(el, COLUMN.clone()) }
}

/// What a list or an item is while its overflow scrolls (`scroll_area`).
static UL_BOX: Kind = scroll_box("ul", Some(1.0), box_finish);
static OL_BOX: Kind = scroll_box("ol", Some(1.0), box_finish);
static LI_BOX: Kind = scroll_box("li", None, box_finish);
static DL_BOX: Kind = scroll_box("dl", Some(1.0), box_finish);
static DT_BOX: Kind = scroll_box("dt", None, box_finish);
static DD_BOX: Kind = scroll_box("dd", None, box_finish);

const fn list_kind(name: &'static str, arrange: fn(&mut Dom, Key), scrolling: &'static Kind) -> Kind {
    Kind {
        ua_margin: Some(1.0),
        defaults: Some(|_| COLUMN.clone()),
        overflow: Some(block_style),
        scroll_box: Some(scrolling),
        prepare: Some(indent),
        finish: Some(block_finish),
        arrange: Some(arrange),
        ..Kind::block(name, "view")
    }
}

/// Whether `el` is an item its list lays out.
pub(crate) fn in_list(el: &El) -> bool {
    el.attr(IN_LIST.name).is_some()
}

/// An item's own style: in a list as it is, else a block's.
fn item_style(el: &El, own: Style) -> Style {
    if in_list(el) { own } else { block_style(el, own) }
}

tag!(Ul, "ul", list_kind("ul", |dom, key| arrange(dom, key, false), &UL_BOX), [LIST, HTML]);
tag!(Ol, "ol", list_kind("ol", |dom, key| arrange(dom, key, true), &OL_BOX), [LIST, HTML]);
tag!(
    Li,
    "li",
    // `item_finish` reads its attributes and the node.
    Kind { defaults: Some(item_look), overflow: Some(item_style), scroll_box: Some(&LI_BOX), finish: Some(item_finish), pure: true, ..Kind::block("li", "view") },
    [FLOW, HTML]
);
tag!(
    Dl,
    "dl",
    Kind {
        ua_margin: Some(1.0),
        defaults: Some(|_| COLUMN.clone()),
        overflow: Some(block_style),
        scroll_box: Some(&DL_BOX),
        finish: Some(block_finish),
        // `block_finish` reads its attributes and the node.
        pure: true,
        ..Kind::block("dl", "view")
    },
    [LIST, HTML]
);
tag!(
    Dt,
    "dt",
    // `block_finish` reads its attributes and the node.
    Kind { defaults: Some(|_| COLUMN.clone()), overflow: Some(block_style), scroll_box: Some(&DT_BOX), finish: Some(block_finish), pure: true, ..Kind::block("dt", "view") },
    [FLOW, HTML]
);
tag!(
    Dd,
    "dd",
    Kind {
        defaults: Some(|_| COLUMN.clone()),
        overflow: Some(block_style),
        scroll_box: Some(&DD_BOX),
        prepare: Some(indent),
        finish: Some(block_finish),
        ..Kind::block("dd", "view")
    },
    [FLOW, HTML]
);

/// The row of an item's marker and the item.
static ITEM_ROW: Kind = Kind { defaults: Some(|_| ROW.clone()), finish: Some(row_finish), ..Kind::block("li row", "row") };

/// The box a marker hangs in.
static MARKER_BOX: Kind = Kind { defaults: Some(|_| MARKER.clone()), prepare: Some(hang), ..Kind::block("li marker", "view") };

impl Html for Ul {}
impl Html for Ol {}
own_dir!(Li);
impl Html for Dl {}
impl Html for Dt {}
impl Html for Dd {}

/// The fragment a `<li>` stands in until a list arranges it.
fn is_holder(dom: &Dom, el: &El) -> bool {
    matches!(el.kind, ElKind::Fragment(_))
        && matches!(el.children.as_slice(), [item] if dom.get(*item).and_then(El::element_kind).is_some_and(|kind| std::ptr::eq(kind, <Li as Tag>::kind())))
}

/// The items under `key`, in order, through the regions holding them: each one's fragment, or the
/// row a list made of it.
fn items(dom: &Dom, key: Key, out: &mut Vec<Key>) {
    let Some(el) = dom.get(key) else {
        return;
    };
    for &child in &el.children {
        let Some(child_el) = dom.get(child) else {
            continue;
        };
        match child_el.kind {
            ElKind::Fragment(_) if is_holder(dom, child_el) => out.push(child),
            ElKind::Fragment(_) => items(dom, child, out),
            ElKind::Element(kind) if std::ptr::eq(kind, &ITEM_ROW) => out.push(child),
            _ => {}
        }
    }
}

/// Each item of list `key` as the row of its marker and itself, its marker numbered where it is
/// now in an ordered list.
fn arrange(dom: &mut Dom, key: Key, ordered: bool) {
    let mut found = Vec::new();
    items(dom, key, &mut found);
    let start = dom.get(key).and_then(|el| el.attr(START.name)).and_then(AttrValue::as_number).unwrap_or(1.0);
    let mut number = start;
    for item in found {
        let marker = || if ordered { numbered(number) } else { "\u{2022}".to_owned() };
        if dom.get(item).is_some_and(|el| matches!(el.kind, ElKind::Fragment(_))) {
            make_row(dom, item, marker());
        } else if ordered {
            renumber(dom, item, marker());
        }
        number += 1.0;
    }
}

/// The fragment `holder` as the row of `marker` and its item.
fn make_row(dom: &mut Dom, holder: Key, marker: String) {
    let piece = dom.text(marker.into());
    let text = dom.create(ElKind::Element(<TextTag as Tag>::kind()));
    dom.append(text, &[piece]);
    let hung = dom.create(ElKind::Element(&MARKER_BOX));
    dom.append(hung, &[text]);
    let Some(el) = dom.get_mut(holder) else {
        return;
    };
    el.kind = ElKind::Element(&ITEM_ROW);
    let item = el.children[0];
    dom.replace_children(holder, vec![hung, item]);
    dom.set_attr(item, &IN_LIST, true.into(), D_STYLE);
}

/// The marker of `row` reads `marker`.
fn renumber(dom: &mut Dom, row: Key, marker: String) {
    let first = |key: Key| dom.get(key).and_then(|el| el.children.first().copied());
    if let Some(piece) = first(row).and_then(first).and_then(first) {
        dom.set_text(piece, marker.into());
    }
}

/// An ordered list's marker for `number`.
fn numbered(number: f64) -> String {
    format!("{}.", crate::props::number(number))
}

/// An unordered list: its items bulleted.
pub fn ul(props: ElementProps<Ul>) -> Node {
    props.into_node()
}

/// An ordered list: its items numbered from `start`.
pub fn ol(props: ElementProps<Ol>) -> Node {
    props.into_node()
}

/// A list item; in a list, the content beside its marker.
pub fn li(props: ElementProps<Li>) -> Node {
    props.render(|el, ()| {
        let holder = Element::fragment(None);
        let row = holder.key();
        // The row a list makes of it takes its `inert`.
        if let Prop::Dynamic(read) = el.watched(inert) {
            effect(move || {
                read();
                crate::dom::with(|dom| dom.element_changed(row, D_PROPS));
            });
        }
        holder.children(el.into_node());
        holder.into_node()
    })
}

/// A description list: terms and their definitions.
pub fn dl(props: ElementProps<Dl>) -> Node {
    props.into_node()
}

/// A term of a description list.
pub fn dt(props: ElementProps<Dt>) -> Node {
    props.into_node()
}

/// A definition of a description list: indented 40px.
pub fn dd(props: ElementProps<Dd>) -> Node {
    props.into_node()
}

macro_rules! lists {
    ($($tag:ty),*) => {$(
        props! {
            impl ElementProps<$tag> => LIST {
                pub fn children(self, children: impl View) -> Self {
                    self.eager_children(children)
                }
            }
        }
    )*};
}

lists!(Dl);

props! {
    impl ElementProps<Ul> => LIST {
        pub fn children(self, children: impl View) -> Self {
            self.eager_children(children)
        }

        /// The number its first item would count from (an ordered list's): its bullets show none.
        pub fn start(self, _start: impl IntoProp<Prop<f64>>) -> Self {
            self
        }
    }
}

props! {
    impl ElementProps<Ol> => LIST {
        pub fn children(self, children: impl View) -> Self {
            self.eager_children(children)
        }

        /// The number its first item counts from.
        pub fn start(self, start: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr_marking(&START, start.into_prop(), D_CHILDREN);
            self
        }
    }
}

macro_rules! flowing {
    ($($tag:ty),*) => {$(
        props! {
            impl ElementProps<$tag> => FLOW {
                /// Its runs of text and phrasing elements among boxes are one text each.
                pub fn children(self, children: impl View) -> Self {
                    self.eager_children(flow(children.into_node()))
                }
            }
        }
    )*};
}

flowing!(Li, Dt, Dd);

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::json;

    /// The marker text of the item at `position`.
    fn marker(app: &mut Headless, position: &[usize]) -> String {
        let mut at = position.to_vec();
        at.extend([0, 0]);
        let id = app.id_at(&at).unwrap();
        app.node(&id).unwrap().text
    }

    #[test]
    fn an_ordered_list_numbers_its_items_from_start() {
        let mut app = Headless::new(|| view! { <ol start={7}><li>"seven"</li>"loose"<li>"eight"</li></ol> }, None);
        assert_eq!(marker(&mut app, &[0, 0]), "7.");
        assert_eq!(marker(&mut app, &[0, 2]), "8.");
        let loose = app.id_at(&[0, 1]).unwrap();
        assert_eq!(app.node(&loose).unwrap().text, "loose", "what is no item stays");
    }

    #[test]
    fn an_item_is_a_row_of_its_marker_and_its_content() {
        let mut app = Headless::new(|| view! { <ul><li id="one" style={{ foreground: "#ff0000" }} inert>"one"</li></ul> }, None);
        assert_eq!(marker(&mut app, &[0, 0]), "\u{2022}");
        let row = app.id_at(&[0, 0]).unwrap();
        let row = app.node(&row).unwrap();
        assert_eq!(row.kind_name(), "row");
        assert!(row.inert, "the row takes its item's inert");
        let item = app.node("one").unwrap();
        assert!(!item.inert);
        assert_eq!(item.style.to_json().get("flex"), Some(&json!(1)));
        assert_eq!(item.style.to_json().get("foreground"), Some(&json!("#ff0000")));
        let hung = &row.children[0];
        assert_eq!(hung.style.to_json().get("left"), Some(&json!(-40)));
    }

    #[test]
    fn right_to_left_the_indent_and_markers_are_on_the_right() {
        let mut app = Headless::new(|| view! { <ul style={{ textDirection: "rtl" }}><li>"one"</li></ul> }, None);
        let list = app.id_at(&[0]).unwrap();
        let list = app.node(&list).unwrap();
        assert_eq!(list.style.to_json().get("padding"), Some(&json!({ "right": 40 })));
        assert_eq!(list.children[0].children[0].style.to_json().get("right"), Some(&json!(-40)));
    }

    #[test]
    fn runs_of_text_and_phrasing_in_an_item_are_one_text() {
        let mut app = Headless::new(|| view! { <dl><dd>"plain "<em>"em"</em><Text>"box"</Text></dd></dl> }, None);
        let dd = app.id_at(&[0, 0]).unwrap();
        let dd = app.node(&dd).unwrap();
        assert_eq!(dd.children.len(), 2);
        assert_eq!(dd.children[0].text, "plain em");
        assert_eq!(dd.children[1].text, "box");
    }
    #[test]
    fn items_regions_add_remove_and_move_are_marked_as_a_fresh_render_marks_them() {
        use crate::elements::html_global::follows;
        follows(
            vec![1, 2, 3],
            vec![3, 4, 1],
            |rows| view! { <ol start={5}><For each={move || rows.get()} key={|row: &i32| *row}>{|row: i32| view! { <li>"item "{row}</li> }}</For></ol> },
            || view! { <ol start={5}><li>"item 3"</li><li>"item 4"</li><li>"item 1"</li></ol> },
        );
        follows(
            true,
            false,
            |shown| view! { <ol><li>"a"</li><Show when={move || shown.get()}><li>"b"</li></Show>"loose"<li>"c"</li></ol> },
            || view! { <ol><li>"a"</li>"loose"<li>"c"</li></ol> },
        );
        follows(
            1,
            3,
            |count| view! { <ul>{move || (0..count.get()).map(|n| view! { <li>{n}</li> }).collect::<Vec<_>>()}</ul> },
            || view! { <ul><li>"0"</li><li>"1"</li><li>"2"</li></ul> },
        );
    }

    #[test]
    fn moved_items_keep_their_rows_and_take_new_numbers() {
        use tarve_native::host::{Command, TreeMutation};
        let slot = std::rc::Rc::new(std::cell::Cell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let rows = signal(vec![1, 2, 3]);
                handle.set(Some(rows));
                view! { <ol><For each={move || rows.get()} key={|row: &i32| *row}>{|row: i32| view! { <li>"item "{row}</li> }}</For></ol> }
            },
            None,
        );
        let ids: Vec<String> = (0..3).map(|index| app.id_at(&[0, index]).unwrap()).collect();
        slot.get().unwrap().set(vec![3, 1, 2]);
        app.advance(std::time::Duration::ZERO);
        let created = app.commands().iter().any(|command| {
            matches!(command, Command::Mutate { mutations } if mutations.iter().any(|mutation| matches!(mutation, TreeMutation::Create { .. })))
        });
        assert!(!created, "no row is built again");
        let moved: Vec<String> = (0..3).map(|index| app.id_at(&[0, index]).unwrap()).collect();
        assert_eq!(moved, [ids[2].clone(), ids[0].clone(), ids[1].clone()]);
        assert_eq!((0..3).map(|index| marker(&mut app, &[0, index])).collect::<Vec<_>>(), ["1.", "2.", "3."]);
    }

    #[test]
    fn a_long_list_sends_only_the_item_added_and_the_markers_that_change() {
        use crate::elements::html_global::sent;
        let slot = std::rc::Rc::new(std::cell::Cell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let rows = signal((0..2000).collect::<Vec<i32>>());
                handle.set(Some(rows));
                view! { <ol><For each={move || rows.get()} key={|row: &i32| *row}>{|row: i32| view! { <li>{row}</li> }}</For></ol> }
            },
            None,
        );
        let rows = slot.get().unwrap();
        sent(&mut app);
        rows.update(|rows| rows.push(2000));
        app.advance(std::time::Duration::ZERO);
        assert_eq!(sent(&mut app), (1, Vec::new(), 1, 0), "the item added, and the list's children");
        assert_eq!(marker(&mut app, &[0, 2000]), "2001.");
        rows.update(|rows| rows.insert(0, -1));
        app.advance(std::time::Duration::ZERO);
        let (creates, texts, children, removes) = sent(&mut app);
        assert_eq!((creates, children, removes), (1, 1, 0), "no item is built again");
        assert_eq!(texts.len(), 2001, "each item's marker moved on by one");
        assert!(texts.iter().all(|(_, text)| text.ends_with('.')), "only markers change");
        assert_eq!((marker(&mut app, &[0, 0]), marker(&mut app, &[0, 1]), marker(&mut app, &[0, 2001])), (String::from("1."), String::from("2."), String::from("2002.")));
    }

    #[test]
    fn its_start_and_an_items_inert_follow_signals() {
        crate::elements::html_global::follows(1.0, 5.0, |start| view! { <ol start={move || start.get()}><li>"a"</li><li>"b"</li></ol> }, || view! { <ol start={5}><li>"a"</li><li>"b"</li></ol> });
        crate::elements::html_global::follows(false, true, |inert| view! { <ul><li inert={move || inert.get()}>"a"</li></ul> }, || view! { <ul><li inert>"a"</li></ul> });
    }
}