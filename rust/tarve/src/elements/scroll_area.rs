//! Overflow on HTML elements (reconciler/intrinsics.ts `expandIntrinsic`, `scrollBox`), read from
//! the own style as written (classes under it), its variants unfolded, as TSX reads it.
//!
//! A `<div>` (and what compiles as one: the sectioning boxes, `<dialog>`, `<form>`) whose
//! `overflow`, `overflowX` or `overflowY` scrolls is a `Scroll` along that axis: its kind resolves
//! to `scroll`, Scroll's look goes under its style (`div_overflow`). A block of
//! `tarve_style::host::SCROLLING_BLOCKS` compiles to no div, so its element becomes the scroll area
//! (its kind's `scroll_box`, `SCROLL_AREA`): its box's style, its user-agent margins, its id, ref,
//! handlers and semantics; the element laying out what it holds is an element of its own inside
//! (`SCROLL_CONTENT`, `{id}-content`), with the content's style and the other props
//! (`block_overflow`). It settles each time it compiles; a change of native kind sends the window's
//! tree whole (`Dom::replace_for`), as TSX does. A block that clips takes `overflowX`/`overflowY`
//! as one `overflow`. A block laid out inside an element of its own (a table in its column,
//! `Kind::scroll_holder`) makes that element its scroll area instead: the holder takes its id,
//! ARIA, handlers and box style, the block (`SCROLL_CONTENT`) the content's style and
//! `{id}-content`, and a ref to it reaches the holder (`node_of`).
//!
//! Differs from TSX: TSX cannot render a `<details>` without an id whose overflow scrolls ("Duplicate
//! node id": `scrollBox` expands its content at the scroll area's path, which the details element
//! takes as its id); here the scroll area is around it, each with an id of its own.
use crate::components::scroll::LOOK;
use crate::compile::raw_style;
use crate::dom::kind::{Content, Holder, Kind};
use crate::dom::{D_PROPS, Dom, El, ElKind, Key, SCROLL_AREA, SCROLL_CONTENT};
use crate::elements::attrs::INERT;
use crate::style::{Style, StyleKey, StyleValue};
use std::sync::Arc;
use tarve_native::host::Node as NativeNode;
use tarve_style::HostKey;
use tarve_style::host::{BlockOverflow, ScrollAxis, block_overflow, div_overflow};

type Finish = fn(&Dom, &El, &mut NativeNode, &mut Style);

/// Whether `style` writes an overflow key.
fn has_overflow(style: &Style) -> bool {
    style.contains(StyleKey::Overflow) || style.contains_host(HostKey::OverflowX) || style.contains_host(HostKey::OverflowY)
}

/// Whether any layer of `el`'s own style writes an overflow key: only then is it read.
pub(crate) fn writes_overflow(el: &El) -> bool {
    has_overflow(&el.style)
        || el.classes().is_some_and(|classes| has_overflow(&classes.style))
        || el.layers().is_some_and(|layers| layers.under.iter().chain(&layers.over).any(has_overflow))
}

/// The axis a div's own overflow scrolls it along, if it does.
pub(crate) fn div_axis(el: &El) -> Option<ScrollAxis> {
    if !writes_overflow(el) {
        return None;
    }
    div_overflow(&el.own_style()).0
}

/// A div's own style, its overflow keys read (`Kind::overflow`).
pub(crate) fn div_style(_: &El, own: Style) -> Style {
    if has_overflow(&own) { div_overflow(&own).1 } else { own }
}

/// A scrolling div's look: Scroll's (`Kind::defaults`).
pub(crate) fn div_look(el: &El) -> Style {
    if div_axis(el).is_some() { LOOK.clone() } else { Style::new() }
}

/// A scrolling div's node scrolls along its axis.
pub(crate) fn div_finish(el: &El, node: &mut NativeNode) {
    if let Some(axis) = div_axis(el) {
        node.set_scroll_orientation(axis.name().to_owned());
    }
}

/// A block's own style while it does not scroll: `overflowX` and `overflowY` one `overflow` when it
/// clips (`Kind::overflow`).
pub(crate) fn block_style(_: &El, own: Style) -> Style {
    if !has_overflow(&own) {
        return own;
    }
    match block_overflow(&own) {
        BlockOverflow::Style(style) => style,
        BlockOverflow::Scroll { .. } => own,
    }
}

/// The kind a block named `name` (with its user-agent margin) is while it scrolls; `finish` writes
/// its node (`box_finish`, and what the block's user-agent box adds).
pub(crate) const fn scroll_box(name: &'static str, ua_margin: Option<f64>, finish: Finish) -> Kind {
    Kind { ua_margin, defaults: Some(|_| LOOK.clone()), overflow: Some(box_style), prepare: Some(box_prepare), finish: Some(finish), ..Kind::block(name, "scroll") }
}

/// A scroll area's style: its block's box, overflow keys read as a div's.
fn box_style(_: &El, own: Style) -> Style {
    match block_overflow(&own) {
        BlockOverflow::Scroll { outer, .. } => div_overflow(&outer).1,
        BlockOverflow::Style(style) => style,
    }
}

/// The em of a user-agent margin is the block's font size, which its content holds.
fn box_prepare(dom: &Dom, el: &El, mut style: Style) -> Style {
    if el.element_kind().is_some_and(|kind| kind.ua_margin.is_some())
        && let Some(content) = el.children.first().and_then(|content| dom.get(*content))
        && let Some(size) = raw_style(content).get(StyleKey::FontSize).filter(|size| matches!(size, StyleValue::Number(_)))
    {
        style.set(StyleKey::FontSize, size.clone());
    }
    style
}

/// A scroll area's node scrolls along its axis.
pub(crate) fn box_finish(_: &Dom, el: &El, node: &mut NativeNode, _: &mut Style) {
    if let BlockOverflow::Scroll { outer, .. } = block_overflow(&el.own_style())
        && let (Some(axis), _) = div_overflow(&outer)
    {
        node.set_scroll_orientation(axis.name().to_owned());
    }
}

/// The props a scroll area keeps of its block (intrinsics.ts `NODE_PROPS`, its handlers aside),
/// and `inert`, which the element a block expands to takes (reconciler.ts).
fn is_box_prop(name: &str) -> bool {
    matches!(
        name,
        "role" | "aria" | "ariaLabel" | "focusable" | "autoFocus" | "keepFocus" | "draggable" | "dropTarget" | "fileDropTarget"
            | "motionFrom" | "motionWait" | "followTail" | "inert"
    ) || name.starts_with("aria-")
}

/// Makes `key` what its overflow makes it as it compiles: a block whose own style scrolls the scroll
/// area around its content, one that no longer does the block again.
pub(crate) fn settle(dom: &mut Dom, key: Key) {
    let Some(el) = dom.get(key) else {
        return;
    };
    let kind = el.element_kind();
    if let Some((holder, scroll_box)) = kind.and_then(|kind| kind.scroll_holder.zip(kind.scroll_box)) {
        return settle_held(dom, key, holder, scroll_box);
    }
    let wrapped = el.flags & SCROLL_AREA != 0;
    let scroll_box = kind.and_then(|kind| kind.scroll_box);
    if !wrapped && scroll_box.is_none() {
        return;
    }
    // An item its list lays out is no block of its own (html-elements.ts `expandHtml`).
    let scrolls = writes_overflow(el)
        && !crate::elements::lists::in_list(el)
        && matches!(block_overflow(&el.own_style()), BlockOverflow::Scroll { .. });
    match (wrapped, scroll_box) {
        (true, _) if scrolls => return sync(dom, key),
        (true, _) => unwrap(dom, key),
        (false, Some(scroll_box)) if scrolls => wrap(dom, key, scroll_box),
        _ => return,
    }
    rebuilt(dom, key);
}

/// `key`, a node of another kind now: what it sent is no longer what it compiles from.
fn rebuilt(dom: &mut Dom, key: Key) {
    let live = dom.get_mut(key).is_some_and(|el| {
        if el.live() {
            el.compiled = None;
        }
        el.live()
    });
    if live {
        dom.replace_for(key);
    }
}

/// `key` becomes its scroll area, `scroll_box`: what it holds goes into its content (the one it
/// had, or a new element of its kind), whose key it gives.
fn enclose(dom: &mut Dom, key: Key, scroll_box: &'static Kind) -> Option<Key> {
    let el = dom.get(key)?;
    let ElKind::Element(kind) = el.kind else {
        return None;
    };
    let kept = match el.children.as_slice() {
        [only] => Some(*only).filter(|only| dom.get(*only).is_some_and(|content| content.flags & SCROLL_CONTENT != 0)),
        _ => None,
    };
    let content = match kept {
        Some(content) => content,
        None => {
            let content = dom.create(ElKind::Element(kind));
            let children = dom.get_mut(key).map(|el| std::mem::replace(&mut el.children, vec![content])).unwrap_or_default();
            for child in &children {
                if let Some(child) = dom.get_mut(*child) {
                    child.parent = Some(content);
                }
            }
            if let Some(inner) = dom.get_mut(content) {
                inner.parent = Some(key);
                inner.children = children;
                inner.flags |= SCROLL_CONTENT;
            }
            content
        }
    };
    if let Some(inner) = dom.get_mut(content) {
        inner.kind = ElKind::Element(kind);
    }
    if let Some(el) = dom.get_mut(key) {
        el.kind = ElKind::Element(scroll_box);
    }
    Some(content)
}

/// Scroll area `key` is the element it was again, its content a fragment in its place, whose key
/// it gives.
fn release(dom: &mut Dom, key: Key) -> Option<Key> {
    let content = dom.get(key).and_then(|el| el.children.first().copied())?;
    let Some(ElKind::Element(kind)) = dom.get(content).map(|inner| inner.kind) else {
        return None;
    };
    if let Some(el) = dom.get_mut(key) {
        el.kind = ElKind::Element(kind);
        el.flags &= !SCROLL_AREA;
    }
    if let Some(inner) = dom.get_mut(content) {
        inner.kind = ElKind::Fragment(None);
        inner.style = Style::new();
    }
    Some(content)
}

/// `key` (not scrolling) becomes its scroll area, its content taking the props that are not its
/// box's.
fn wrap(dom: &mut Dom, key: Key, scroll_box: &'static Kind) {
    let Some(content) = enclose(dom, key, scroll_box) else {
        return;
    };
    if let Some(el) = dom.get_mut(key) {
        el.flags |= SCROLL_AREA;
    }
    dom.move_attrs(key, content, |name| !is_box_prop(name));
    sync(dom, key);
}

/// Scroll area `key` is its block again, the props its content took back.
fn unwrap(dom: &mut Dom, key: Key) {
    let Some(content) = release(dom, key) else {
        return;
    };
    dom.move_attrs(content, key, |_| true);
    dom.rename(content, None);
}

/// Scroll area `key`'s content as its own style and id are now: the content's half of the style,
/// no margin (its box has them), `{id}-content`, and its `inert` when it is a text.
fn sync(dom: &mut Dom, key: Key) {
    let Some(el) = dom.get(key) else {
        return;
    };
    let Some(&content) = el.children.first() else {
        return;
    };
    let BlockOverflow::Scroll { content: style, .. } = block_overflow(&el.own_style()) else {
        return;
    };
    let id = el.app_id().map(|id| &**id).map(|id| format!("{id}-content"));
    let inert = el.attr(INERT.name).cloned();
    let text = dom.get(content).and_then(El::element_kind).is_some_and(|kind| kind.content == Content::Text);
    dom.replace_style(content, style.with(StyleKey::Margin, 0));
    if dom.get(content).is_some_and(|inner| inner.app_id().map(|id| &**id) != id.as_deref()) {
        dom.rename(content, id.as_deref());
    }
    if text {
        dom.write_attr(content, &INERT, inert, D_PROPS);
    }
}

/// A block whose scroll area is the element around it (`Kind::scroll_holder`: a table's column)
/// as it compiles, as `settle` makes one that is its own.
fn settle_held(dom: &mut Dom, key: Key, holder_of: Holder, scroll_box: &'static Kind) {
    let Some(el) = dom.get(key) else {
        return;
    };
    let wrapped = el.flags & SCROLL_CONTENT != 0;
    if !wrapped && !writes_overflow(el) {
        return;
    }
    let scrolls = writes_overflow(el) && matches!(block_overflow(&el.own_style()), BlockOverflow::Scroll { .. });
    let Some(holder) = holder_of(dom, key) else {
        return;
    };
    match (wrapped, scrolls) {
        (true, true) => return sync_held(dom, key, holder),
        (true, false) => unwrap_held(dom, key, holder),
        (false, true) => wrap_held(dom, key, holder, scroll_box),
        (false, false) => return,
    }
    rebuilt(dom, holder);
}

/// `holder` becomes the scroll area of `key` in it: what it holds goes into a content of its kind
/// (with its style, no margin), `key`'s ARIA, handlers and the props of a node go to it, and its
/// id (`key` then `{id}-content`). The holder keeps its own `inert`.
fn wrap_held(dom: &mut Dom, key: Key, holder: Key, scroll_box: &'static Kind) {
    let style = dom.get(holder).map(|el| el.style.clone()).unwrap_or_default();
    let Some(content) = enclose(dom, holder, scroll_box) else {
        return;
    };
    dom.replace_style(content, style.with(StyleKey::Margin, 0));
    dom.move_attrs(key, holder, |name| is_box_prop(name) && name != INERT.name);
    move_handlers(dom, key, holder);
    if let Some(el) = dom.get_mut(key) {
        el.flags |= SCROLL_CONTENT;
    }
    sync_held(dom, key, holder);
}

/// `holder` is no scroll area of `key` any more: what it took goes back.
fn unwrap_held(dom: &mut Dom, key: Key, holder: Key) {
    let id = given_id(dom, key, holder);
    let mut style = dom.get(holder).and_then(|el| el.children.first()).and_then(|content| dom.get(*content)).map(|inner| inner.style.clone()).unwrap_or_default();
    style.remove(StyleKey::Margin);
    if release(dom, holder).is_none() {
        return;
    }
    dom.replace_style(holder, style);
    dom.move_attrs(holder, key, |name| name != INERT.name);
    move_handlers(dom, holder, key);
    if let Some(el) = dom.get_mut(key) {
        el.flags &= !SCROLL_CONTENT;
    }
    dom.rename(holder, None);
    dom.rename(key, id.as_deref());
}

/// Scroll area `holder` as `key`'s own style and id are now: the box's half of the style, the id
/// `key` was given.
fn sync_held(dom: &mut Dom, key: Key, holder: Key) {
    let Some(el) = dom.get(key) else {
        return;
    };
    let BlockOverflow::Scroll { outer, .. } = block_overflow(&el.own_style()) else {
        return;
    };
    dom.replace_style(holder, outer);
    let id = given_id(dom, key, holder);
    if dom.get(holder).and_then(|el| el.app_id().cloned()) != id {
        dom.rename(key, id.as_deref().map(|id| format!("{id}-content")).as_deref());
        dom.rename(holder, id.as_deref());
    }
}

/// The id `key` was given (a reactive one written since too), which its scroll area `holder` has
/// while it scrolls.
fn given_id(dom: &Dom, key: Key, holder: Key) -> Option<Arc<str>> {
    let id = dom.get(key)?.app_id().cloned();
    match (&id, dom.get(holder).and_then(|el| el.app_id().cloned())) {
        (Some(own), Some(held)) if own.strip_suffix("-content") == Some(&*held) => Some(held),
        _ => id,
    }
}

fn move_handlers(dom: &mut Dom, from: Key, to: Key) {
    let Some(mut handlers) = dom.get_mut(from).map(|el| el.take_handlers().peekable()) else {
        return;
    };
    if handlers.peek().is_some()
        && let Some(el) = dom.get_mut(to)
    {
        el.vectors().1.extend(handlers);
    }
}

/// The element whose node a ref to `key` reaches: its holder while that is its scroll area.
pub(crate) fn node_of(dom: &Dom, key: Key) -> Key {
    let Some(el) = dom.get(key).filter(|el| el.flags & SCROLL_CONTENT != 0) else {
        return key;
    };
    el.element_kind().and_then(|kind| kind.scroll_holder).and_then(|holder| holder(dom, key)).unwrap_or(key)
}

/// A block whose holder is its scroll area: its own style the content's half while it scrolls, its
/// overflow keys read as `block_style` while it does not (`Kind::overflow`).
pub(crate) fn content_style(_: &El, own: Style) -> Style {
    if !has_overflow(&own) {
        return own;
    }
    match block_overflow(&own) {
        BlockOverflow::Style(style) => style,
        BlockOverflow::Scroll { content, .. } => content,
    }
}

use super::{blocks, details, dialog, form_element, html, lists, sections, table};
super::html_global::on_scroll!(
    html::Div, sections::Nav, sections::Main, sections::Header, sections::Footer, sections::Aside, sections::Search,
    sections::Article, sections::Section, sections::Figure, sections::Figcaption, sections::Address, sections::Math,
    dialog::Dialog, form_element::Form, html::P, html::Pre, html::H1, html::H2, html::H3, html::H4, html::H5, html::H6,
    lists::Ul, lists::Ol, lists::Li, lists::Dl, lists::Dt, lists::Dd, blocks::Blockquote, details::Details, table::Table,
);

#[cfg(test)]
mod tests {
    use crate::elements::html_global::follows;
    use crate::prelude::*;
    use crate::style::{Style, StyleKey};
    use crate::testing::Headless;
    use serde_json::{Value, json};
    use tarve_style::HostKey;

    fn pad(padding: i32) -> Style {
        Style::new().with(StyleKey::Padding, padding)
    }

    fn node(app: &mut Headless, id: &str) -> Value {
        serde_json::to_value(app.node(id).unwrap_or_else(|| panic!("no node {id}"))).unwrap()
    }

    #[test]
    fn a_div_whose_overflow_scrolls_is_a_scroll_area_along_its_axis() {
        let mut app = Headless::new(
            || {
                view! {
                    <div>
                        <div id="v" style={{ overflow: "auto", display: "flex", padding: 4 }} onClick={|_| {}}>"a"</div>
                        <div id="h" style={{ overflowX: "scroll", overflowY: "hidden" }}>"b"</div>
                        <div id="clip" style={{ overflowY: "hidden" }}>"c"</div>
                        <section id="s" class="overflow-auto">"d"</section>
                        <div id="md" class="md:overflow-auto">"e"</div>
                    </div>
                }
            },
            Some((800.0, 600.0)),
        );
        let v = node(&mut app, "v");
        assert_eq!((&v["kind"], &v["scrollOrientation"]), (&json!("scroll"), &json!("vertical")));
        assert_eq!(v["style"], json!({ "minHeight": 0, "shrink": 1, "scrollbarColor": "#d4d4d8", "display": "flex", "direction": "row", "padding": 4 }));
        assert_eq!(node(&mut app, "h")["scrollOrientation"], "horizontal");
        let clip = node(&mut app, "clip");
        assert_eq!((&clip["kind"], &clip["style"]), (&json!("view"), &json!({ "overflow": "hidden" })));
        assert_eq!(node(&mut app, "s")["kind"], "scroll");
        // A variant's overflow is no scroll area's, as TSX reads it: it goes to native as it is.
        let md = node(&mut app, "md");
        assert_eq!((&md["kind"], &md["style"]["overflow"]), (&json!("view"), &json!("auto")));
    }

    #[test]
    fn a_block_that_scrolls_is_the_scroll_area_around_its_content() {
        let mut app = Headless::new(
            || {
                view! {
                    <div>
                        <p id="p" style={{ overflow: "auto", padding: 8, height: 40, color: "#ff0000", hover: { color: "#00ff00" } }} ariaLabel="Note" inert size={20}>"text"</p>
                        <p id="clip" style={{ overflowX: "hidden" }}>"plain"</p>
                    </div>
                }
            },
            None,
        );
        let outer = node(&mut app, "p");
        assert_eq!((&outer["kind"], &outer["scrollOrientation"], &outer["inert"]), (&json!("scroll"), &json!("vertical"), &json!(true)));
        assert_eq!(outer["aria"]["label"], "Note");
        assert_eq!(outer["style"]["padding"], 8);
        assert_eq!(outer["style"]["height"], 40);
        assert_eq!(outer["style"]["fontSize"], 20, "the em of its margins");
        assert_eq!(outer["style"]["margin"], json!({ "top": 20, "right": 0, "bottom": 20, "left": 0 }));
        assert_eq!(outer["style"]["hover"], json!({ "foreground": "#00ff00" }));
        let inner = &outer["children"][0];
        assert_eq!((&inner["id"], &inner["kind"], &inner["text"]), (&json!("p-content"), &json!("text"), &json!("text")));
        assert_eq!((&inner["style"]["padding"], &inner["style"]["margin"], &inner["style"]["foreground"]), (&json!(0), &json!(0), &json!("#ff0000")));
        assert_eq!(inner["inert"], true, "a text takes its inert");
        assert!(inner["aria"]["label"].is_null());
        let clip = node(&mut app, "clip");
        assert_eq!((&clip["kind"], &clip["style"]["overflow"]), (&json!("text"), &json!("hidden")));
    }

    #[test]
    fn its_handlers_are_its_scroll_areas() {
        let clicks = std::rc::Rc::new(std::cell::Cell::new(0));
        let seen = clicks.clone();
        let mut app = Headless::new(move || view! { <ul id="list" style={{ overflowY: "auto" }} onClick={move |_| seen.set(seen.get() + 1)}><li>"a"</li></ul> }, None);
        app.fire(&[0], "onClick", &[]).unwrap();
        assert_eq!(clicks.get(), 1);
        assert!(app.fire(&[0, 0], "onClick", &[]).is_err(), "its content takes none");
    }

    #[test]
    fn lists_number_and_indent_inside_their_scroll_area() {
        let mut app = Headless::new(|| view! { <ol id="o" start={3} style={{ overflowX: "auto" }}><li>"a"</li><li>"b"</li></ol> }, None);
        let outer = node(&mut app, "o");
        assert_eq!((&outer["kind"], &outer["scrollOrientation"]), (&json!("scroll"), &json!("horizontal")));
        let list = &outer["children"][0];
        assert_eq!(list["id"], "o-content");
        assert_eq!(list["style"]["padding"], json!({ "left": 40 }));
        let markers: Vec<&Value> = list["children"].as_array().unwrap().iter().map(|row| &row["children"][0]["children"][0]["text"]).collect();
        assert_eq!(markers, [&json!("3."), &json!("4.")]);
    }

    #[test]
    fn an_item_its_list_lays_out_takes_its_overflow_as_it_is() {
        let mut app = Headless::new(|| view! { <div><ul><li id="in" style={{ overflow: "auto" }}>"a"</li></ul><li id="alone" style={{ overflow: "auto" }}>"b"</li></div> }, None);
        let inside = node(&mut app, "in");
        assert_eq!((&inside["kind"], &inside["style"]["overflow"]), (&json!("view"), &json!("auto")));
        assert_eq!(node(&mut app, "alone")["kind"], "scroll");
    }

    #[test]
    fn its_overflow_follows_a_signal_as_a_fresh_render_shows_it() {
        follows(
            false,
            true,
            |on| view! { <p id="p" style={move || if on.get() { pad(4).with(StyleKey::Overflow, "auto") } else { pad(4) }}>"text"</p> },
            || view! { <p id="p" style={{ overflow: "auto", padding: 4 }}>"text"</p> },
        );
        follows(
            true,
            false,
            |on| view! { <ul style={move || if on.get() { Style::new().with(StyleKey::Overflow, "auto") } else { Style::new() }}><li>"a"</li><li>"b"</li></ul> },
            || view! { <ul><li>"a"</li><li>"b"</li></ul> },
        );
        follows(
            String::from("p-2"),
            String::from("p-2 overflow-x-auto"),
            |class| view! { <blockquote class={move || class.get()}>"q"</blockquote> },
            || view! { <blockquote class="p-2 overflow-x-auto">"q"</blockquote> },
        );
        follows(
            String::from("auto"),
            String::from("hidden"),
            |overflow| view! { <div style={move || Style::new().with_host(HostKey::OverflowX, overflow.get())}>"x"</div> },
            || view! { <div style={{ overflowX: "hidden" }}>"x"</div> },
        );
        follows(
            String::from("overflow-auto"),
            String::from("overflow-x-auto overflow-y-hidden"),
            |class| view! { <div class={move || class.get()}>"x"</div> },
            || view! { <div class="overflow-x-auto overflow-y-hidden">"x"</div> },
        );
        follows(
            1.0,
            5.0,
            |start| view! { <ol start={move || start.get()} style={{ overflow: "auto" }}><li>"a"</li></ol> },
            || view! { <ol start={5} style={{ overflow: "auto" }}><li>"a"</li></ol> },
        );
    }

    #[test]
    fn children_added_later_lay_out_in_its_content() {
        follows(
            1,
            3,
            |count| view! { <ol style={{ overflow: "auto" }}>{move || (0..count.get()).map(|n| view! { <li>{n}</li> }).collect::<Vec<_>>()}</ol> },
            || view! { <ol style={{ overflow: "auto" }}><li>"0"</li><li>"1"</li><li>"2"</li></ol> },
        );
    }

    #[test]
    fn a_details_scroll_area_names_its_content_and_button() {
        let mut app = Headless::new(|| view! { <details id="d" open={true} style={{ overflow: "auto" }}><summary>"s"</summary>"body"</details> }, None);
        assert_eq!(node(&mut app, "d")["kind"], "scroll");
        assert_eq!(node(&mut app, "d-content")["children"].as_array().map(Vec::len), Some(2));
        assert!(app.node("d-content-summary").is_some());
    }

    #[test]
    fn a_details_without_an_id_scrolls_with_ids_of_its_own() {
        fn ids(node: &Value, seen: &mut Vec<String>) {
            seen.extend(node["id"].as_str().map(str::to_string));
            node["children"].as_array().into_iter().flatten().for_each(|child| ids(child, seen));
        }
        let mut app = Headless::new(|| view! { <details open={true} class="overflow-auto"><summary>"s"</summary>"body"</details> }, None);
        let document = app.document();
        let details = &document["root"]["children"][0];
        assert_eq!(details["kind"], "scroll");
        assert_eq!(details["children"][0]["children"].as_array().map(Vec::len), Some(2));
        let mut seen = Vec::new();
        ids(details, &mut seen);
        let count = seen.len();
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), count, "unique ids");
    }

    #[test]
    fn its_scroll_area_reports_its_scrolling() {
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = seen.clone();
        let table = seen.clone();
        let mut app = Headless::new(
            move || {
                view! {
                    <div>
                        <p style={{ overflow: "auto" }} onScroll={move |offset, _, _| log.borrow_mut().push(offset)}>"a"</p>
                        <table style={{ overflowX: "auto" }} onScroll={move |offset, _, _| table.borrow_mut().push(-offset)}><tr><td>"b"</td></tr></table>
                    </div>
                }
            },
            None,
        );
        let args = [json!(10), json!(40), json!({ "source": "user" })];
        app.fire(&[0, 0], "onScroll", &args).unwrap();
        app.fire(&[0, 1], "onScroll", &args).unwrap();
        assert_eq!(*seen.borrow(), [10.0, -10.0]);
    }

    #[test]
    fn an_element_without_overflow_costs_nothing_more() {
        use tarve_native::host::Command;
        assert_eq!(std::mem::size_of::<crate::dom::El>(), 112);
        fn count<V: View + 'static>(view: impl FnOnce() -> V + 'static) -> usize {
            let app = Headless::new(view, None);
            let count = crate::dom::with(|dom| dom.len());
            drop(app);
            count
        }
        let plain = count(|| view! { <div><p>"a"</p><ul><li>"b"</li></ul><table><tr><td>"c"</td></tr></table></div> });
        let clipped = count(|| {
            view! { <div><p style={{ overflowX: "hidden" }}>"a"</p><ul style={{ overflow: "hidden" }}><li>"b"</li></ul><table style={{ overflow: "hidden" }}><tr><td>"c"</td></tr></table></div> }
        });
        let scrolled = count(|| {
            view! { <div><p style={{ overflow: "auto" }}>"a"</p><ul style={{ overflow: "auto" }}><li>"b"</li></ul><table style={{ overflow: "auto" }}><tr><td>"c"</td></tr></table></div> }
        });
        assert_eq!((clipped, scrolled), (plain, plain + 3), "an element of its own only for what scrolls");
        let padding = signal(1);
        let mut app = Headless::new(move || view! { <p style={move || pad(padding.get())}>"a"</p> }, None);
        app.commands();
        padding.set(2);
        app.advance(std::time::Duration::ZERO);
        let commands = app.commands();
        assert!(matches!(commands.as_slice(), [Command::SetNodes { nodes }] if nodes.len() == 1), "{commands:?}");
    }
}
