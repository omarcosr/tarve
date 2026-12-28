//! What HTML's block elements share beside html.rs' tables: a div's mouse handlers on a box
//! (`div_mouse!`, table `DIV`), children the markup builds (`flow_children!`, table `FLOW`), their
//! content laid out as CSS flow (`flow`) and the node of a user-agent block (`block_node`). The
//! tables are written per tag: `Container`'s `children` is generic too.
use super::Tag;
use crate::components::TextTag;
use crate::dom::attr::AttrDef;
use crate::dom::{El, ElKind, Element, Key, Node};
use crate::style::{Style, StyleKey};
use tarve_native::host::{Node as NativeNode, NodeStyle};

/// Whether `key` lays out in a line: text or a phrasing element (a dynamic region counts as a box).
fn inline(dom: &crate::dom::Dom, key: Key) -> bool {
    dom.get(key).is_some_and(|el| match el.kind {
        ElKind::Text => true,
        ElKind::Element(kind) => kind.phrasing,
        ElKind::Fragment(_) => false,
    })
}

/// A block's content as CSS lays it out (html-elements.ts `flow`): each run of text and phrasing
/// elements among boxes is one text, styled runs of it; content of text alone, or of boxes alone,
/// stays as it is.
pub(crate) fn flow(content: Node) -> Node {
    let keys = content.into_keys();
    let (lines, texts): (Vec<bool>, Vec<bool>) =
        crate::dom::with(|dom| keys.iter().map(|key| (inline(dom, *key), dom.get(*key).is_some_and(El::is_text))).unzip());
    if texts.iter().all(|text| *text) || lines.iter().all(|line| !line) {
        return Node::from_keys(keys);
    }
    let mut out = Vec::with_capacity(keys.len());
    let mut run: Vec<Key> = Vec::new();
    let flush = |run: &mut Vec<Key>, out: &mut Vec<Key>| match run.as_slice() {
        [] => {}
        [only] if texts[keys.iter().position(|key| key == only).unwrap_or(0)] => out.push(run.remove(0)),
        _ => {
            let text = Element::new(<TextTag as Tag>::kind());
            text.children(Node::from_keys(std::mem::take(run)));
            out.extend(text.into_node().into_keys());
        }
    };
    for (index, key) in keys.iter().enumerate() {
        if lines[index] {
            run.push(*key);
        } else {
            flush(&mut run, &mut out);
            out.push(*key);
        }
    }
    flush(&mut run, &mut out);
    Node::from_keys(out)
}

/// The node of an element HTML lays out as a block of user-agent boxes (html-elements.ts
/// `block`): only its id, ARIA (`role`, `aria`, `aria-*`, not `ariaLabel`), `inert` and focus-within
/// reports stay of what its props wrote.
pub(crate) fn block_node(el: &El, node: &mut NativeNode) {
    let mut block = NativeNode::blank(node.id.clone(), node.kind_name(), NodeStyle::default());
    for (def, value) in el.attrs() {
        if matches!(def.name, "role" | "aria" | "inert") || def.name.starts_with("aria-") {
            (def.apply)(value, &mut block);
        }
    }
    block.report_focus_within = node.report_focus_within;
    *node = block;
}

/// A div's mouse handlers (`DivProps`) on each of `$tag`s, as table `DIV`.
macro_rules! div_mouse {
    ($($tag:ty),* $(,)?) => {$(
        $crate::surface::props! {
            impl $crate::elements::ElementProps<$tag> => DIV {
                /// The pointer came over it (`onHover(true)`).
                pub fn onMouseEnter(self, mut f: impl FnMut() + 'static) -> Self {
                    self.element().on($crate::event::ON_MOUSE_ENTER, move |()| f());
                    self
                }

                /// The pointer left it (`onHover(false)`).
                pub fn onMouseLeave(self, mut f: impl FnMut() + 'static) -> Self {
                    self.element().on($crate::event::ON_MOUSE_LEAVE, move |()| f());
                    self
                }
            }
        }
    )*};
}
pub(crate) use div_mouse;

/// `onScroll` on each of `$tag`s, as table `SCROLLS`: what its overflow makes a scroll area reports.
macro_rules! on_scroll {
    ($($tag:ty),* $(,)?) => {$(
        $crate::surface::props! {
            impl $crate::elements::ElementProps<$tag> => SCROLLS {
                /// It scrolled (its overflow made it a scroll area): the offset, the largest
                /// offset, and what moved it (`user`, `program`).
                pub fn onScroll(self, mut f: impl FnMut(f64, f64, &'static str) + 'static) -> Self {
                    self.element().on($crate::event::ON_SCROLL, move |(offset, max, source)| f(offset, max, source));
                    self
                }
            }
        }
    )*};
}
pub(crate) use on_scroll;

/// `dir` kept apart from the style: an element its parent rebuilds from its markup props (a list's
/// `<li>`, a table's cells) has it before the reconciler turns it into style, and drops it.
pub(crate) static DIR: AttrDef = AttrDef { name: "dir", apply: |_, _| {} };

/// The `textDirection` its `dir` gives `el`, for its defaults (under its own style).
pub(crate) fn dir_style(el: &El, style: Style) -> Style {
    match el.attr(DIR.name).map(|dir| dir.as_text().into_owned()) {
        Some(dir) if dir == "ltr" || dir == "rtl" => style.with(StyleKey::TextDirection, dir),
        _ => style,
    }
}

/// `dir` as `DIR` (see `dir_style`) on each of `$tag`s, as table `HTML`.
macro_rules! own_dir {
    ($($tag:ty),* $(,)?) => {$(
        $crate::surface::props! {
            impl $crate::elements::ElementProps<$tag> => HTML {
                /// HTML `dir`: its `textDirection`, under its style's.
                ["ltr", "rtl"]
                pub fn dir(self, dir: impl $crate::props::IntoProp<$crate::props::Prop<String>>) -> Self {
                    self.element().attr_marking(&$crate::elements::html_global::DIR, dir.into_prop(), $crate::dom::D_STYLE);
                    self
                }
            }
        }
    )*};
}
pub(crate) use own_dir;

/// Renders `dynamic` with a signal at `a`, sets it to `b`, and checks the document is the one a
/// fresh render (`fresh`, at `b`) shows, ids aside.
#[cfg(test)]
pub(crate) fn follows<T: PartialEq + 'static, V: crate::view::View + 'static, W: crate::view::View + 'static>(
    a: T,
    b: T,
    dynamic: impl FnOnce(crate::reactive::Signal<T>) -> V + 'static,
    fresh: impl FnOnce() -> W + 'static,
) {
    use crate::testing::Headless;
    use serde_json::Value;
    fn without_ids(value: &mut Value) {
        match value {
            Value::Object(map) => {
                map.remove("id");
                map.values_mut().for_each(without_ids);
            }
            Value::Array(list) => list.iter_mut().for_each(without_ids),
            _ => {}
        }
    }
    let slot = std::rc::Rc::new(std::cell::Cell::new(None));
    let handle = slot.clone();
    let mut app = Headless::new(
        move || {
            let value = crate::reactive::signal(a);
            handle.set(Some(value));
            dynamic(value)
        },
        None,
    );
    slot.get().expect("the view ran").set(b);
    app.advance(std::time::Duration::ZERO);
    let mut changed = app.document()["root"].take();
    drop(app);
    let mut expected = Headless::new(fresh, None).document()["root"].take();
    without_ids(&mut changed);
    without_ids(&mut expected);
    assert_eq!(changed, expected);
}

/// Children the markup builds, as they are, on each of `$tag`s, as table `FLOW`.
macro_rules! flow_children {
    ($($tag:ty),* $(,)?) => {$(
        $crate::surface::props! {
            impl $crate::elements::ElementProps<$tag> => FLOW {
                pub fn children(self, children: impl $crate::view::View) -> Self {
                    self.eager_children(children)
                }
            }
        }
    )*};
}
pub(crate) use flow_children;

/// What `app` sent since the last call: the nodes it created (each a subtree), the texts it set or
/// patched (`(id, text)`), how many children lists and how many removes.
#[cfg(test)]
pub(crate) fn sent(app: &mut crate::testing::Headless) -> (usize, Vec<(String, String)>, usize, usize) {
    use tarve_native::host::{Command, TreeMutation};
    let (mut creates, mut texts, mut children, mut removes) = (0, Vec::new(), 0, 0);
    for command in app.commands() {
        match command {
            Command::Mutate { mutations } => {
                for mutation in mutations {
                    match mutation {
                        TreeMutation::Create { .. } => creates += 1,
                        TreeMutation::Patch { node } => texts.push((node.id.to_string(), node.text.clone())),
                        TreeMutation::Children { .. } => children += 1,
                        TreeMutation::Remove { .. } => removes += 1,
                    }
                }
            }
            Command::Patch { nodes } => texts.extend(nodes.into_iter().map(|node| (node.id.to_string(), node.text))),
            Command::SetNodes { nodes } => texts.extend(nodes.into_iter().map(|set| (set.id.to_string(), set.text.unwrap_or_default()))),
            other => panic!("unexpected command: {other:?}"),
        }
    }
    (creates, texts, children, removes)
}