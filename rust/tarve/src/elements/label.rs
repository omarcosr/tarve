//! `<label>` (reconciler/intrinsics.ts): a Label (form-controls.ts) holding its children. With
//! `htmlFor` naming a control (an input, a select, a textarea, a button: `labelable`), that
//! control's node is labelled by it (`labelledBy`) and a click on the label activates the control
//! (html-elements.ts `LabelActivation`): it takes focus, or does what a click on it does (a
//! checkbox toggles, a radio is chosen, a colour or file input opens, a button clicks); nothing
//! while the control is disabled. A click on the control itself is the control's alone.
use super::Html;
use super::form::{Spread, named};
use crate::components::Label;
use crate::components::label::IDLE;
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{self, D_PROPS, D_STYLE, D_TEXT, Dom, ElKind, Key, Node};
use crate::elements::{ElementProps, tag};
use crate::event::{ON_CLICK, PointerDetails};
use crate::props::{IntoProp, Prop, create};
use crate::reactive::{Owner, effect, on_cleanup, untrack};
use crate::surface::props;
use crate::view::View;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use tarve_native::host::Command;

/// What activating a label does to its control.
#[derive(Clone)]
pub(crate) enum Activation {
    /// The control takes focus.
    Focus,
    /// What a click on the control does.
    Click,
    /// The control's own activation (a checkbox toggles).
    Run(Rc<dyn Fn()>),
}

/// A window (`None`: the first); labels name controls of their own window, as each window's TSX
/// compile pairs its own.
type Window = Option<Arc<str>>;

/// A control labels can name: the element a label's `labelledBy` goes on (it, or the part a label
/// names), what activating a label does to it, and its window.
struct Labelable {
    native: Key,
    activate: Activation,
    window: Window,
}

thread_local! {
    /// The controls labels can name, by the element each is built as.
    static CONTROLS: RefCell<HashMap<Key, Labelable>> = RefCell::new(HashMap::new());
    /// The labels naming each control id (`htmlFor`) of a window, whether a control has it yet or not.
    static LABELS: RefCell<HashMap<(Window, String), Vec<String>>> = RefCell::new(HashMap::new());
}

/// The ids of the labels naming a node (`labelledBy`), a `Vec<String>`.
static LABELLED_BY: AttrDef = AttrDef {
    name: "labelledBy",
    apply: |value, node| {
        if let Some(ids) = value.get::<Vec<String>>() {
            let labelled_by = &mut node.extra_mut().labelled_by;
            for id in ids {
                if !labelled_by.contains(id) {
                    labelled_by.push(id.clone());
                }
            }
        }
    },
};

/// The control built as `control` can be named by labels (html-elements.ts `labelable`): their
/// ids go on `native` (it, or the part a label names), and a click on one does `activate`; while
/// the current owner lives. Labels name it by its id as it is now, a reactive one followed.
pub(crate) fn labelable(control: Key, native: Key, activate: Activation) {
    let window = crate::api::current_window();
    CONTROLS.with(|controls| controls.borrow_mut().insert(control, Labelable { native, activate, window }));
    match dom::watched(control, |el| el.app_id().cloned()) {
        Prop::Static(_) => labelled(control),
        Prop::Dynamic(id) => {
            effect(move || {
                id();
                labelled(control);
            });
        }
    }
    if Owner::current().is_some() {
        on_cleanup(move || {
            CONTROLS.with(|controls| controls.borrow_mut().remove(&control));
        });
    }
}

/// `labelable` for the control `node` holds: its part of kind `part` (the first under it), else
/// itself.
pub(crate) fn names(node: &Node, part: Option<&str>, activate: Activation) {
    let Some(&control) = node.keys().first() else {
        return;
    };
    let native = match part {
        None => Some(control),
        Some(part) => dom::with(|dom| {
            let mut found = None;
            dom.walk(control, &mut |at, el| {
                if found.is_none() && el.element_kind().is_some_and(|kind| kind.name == part) {
                    found = Some(at);
                }
            });
            found
        }),
    };
    if let Some(native) = native {
        labelable(control, native, activate);
    }
}

/// Control `control` takes the ids of the labels naming its id now.
fn labelled(control: Key) {
    dom::with(|dom| labelled_in(dom, control));
}

fn labelled_in(dom: &mut Dom, control: Key) {
    let Some((native, window)) = CONTROLS.with(|controls| controls.borrow().get(&control).map(|known| (known.native, known.window.clone()))) else {
        return;
    };
    let id = dom.get(control).and_then(|el| el.app_id().cloned());
    let labels = id.and_then(|id| LABELS.with(|labels| labels.borrow().get(&(window, id.to_string())).cloned()));
    dom.write_attr(native, &LABELLED_BY, labels.map(AttrValue::shared), D_PROPS);
}

/// `label` of `window` no longer names `target`.
fn unname(window: &Window, target: &str, label: &str) {
    LABELS.with(|labels| {
        let mut labels = labels.borrow_mut();
        let key = (window.clone(), target.to_string());
        if let Some(named) = labels.get_mut(&key) {
            named.retain(|known| known != label);
            if named.is_empty() {
                labels.remove(&key);
            }
        }
    });
}

/// The control of `window` whose id is `id` now takes the ids of the labels naming it.
fn relabel(window: &Window, id: &str) {
    if let Some(control) = dom::with(|dom| dom.key_in(window.as_deref(), id)) {
        labelled(control);
    }
}

/// Label `label` of `window` names control `target` while the current owner lives.
fn name(window: &Window, target: &str, label: &str) {
    LABELS.with(|labels| labels.borrow_mut().entry((window.clone(), target.to_string())).or_default().push(label.to_string()));
    relabel(window, target);
    if Owner::current().is_some() {
        let (window, target, label) = (window.clone(), target.to_string(), label.to_string());
        on_cleanup(move || {
            unname(&window, &target, &label);
            relabel(&window, &target);
        });
    }
}

/// A label's click: the activation of the control of `window` whose id is `target`, none while it
/// is disabled (read at the click: the control may be built after the label).
fn activate(window: &Window, target: &str, details: PointerDetails) {
    let control = dom::with(|dom| dom.key_in(window.as_deref(), target));
    let Some((native, activation)) = control.and_then(|control| {
        CONTROLS.with(|controls| controls.borrow().get(&control).filter(|known| known.window == *window).map(|known| (known.native, known.activate.clone())))
    }) else {
        return;
    };
    let (enabled, click, id) = dom::with(|dom| (dom.get(native).is_some_and(|el| !el.is_disabled()), dom.handler(native, ON_CLICK.name), dom.native_id(native)));
    if !enabled {
        return;
    }
    match activation {
        Activation::Focus => crate::app::send_own(Command::Focus { id, prevent_scroll: false }),
        Activation::Click => {
            if let Some(click) = click {
                ON_CLICK.call(&click, details);
            }
        }
        Activation::Run(run) => run(),
    }
}

/// The control a label without `htmlFor` names: the first among `children` labels can name
/// (html-elements.ts `labelControl`).
fn first_control(dom: &Dom, children: &[Key]) -> Option<Key> {
    let mut found = Vec::new();
    for &child in children {
        collect(dom, child, &mut found);
    }
    found.into_iter().find(|child| CONTROLS.with(|controls| controls.borrow().contains_key(child)))
}

/// The elements `key` stands for: it, or those a fragment holds.
fn collect(dom: &Dom, key: Key, out: &mut Vec<Key>) {
    match dom.get(key).map(|el| (el.kind, el.children.clone())) {
        Some((ElKind::Fragment(_), children)) => children.into_iter().for_each(|child| collect(dom, child, out)),
        Some((ElKind::Element(_), _)) => out.push(key),
        _ => {}
    }
}

/// The control a label holding one names, and as which id.
#[derive(Clone, PartialEq)]
struct Named {
    control: Key,
    target: String,
    label: String,
    /// It had no id: the label gave it `{label}/control`.
    given: bool,
}

/// A label that holds a control, or something that may give it one: its id, its window, its
/// element, whether the app gave it an `onClick`, and the control it names now.
struct Nesting {
    label: Prop<String>,
    window: Window,
    root: Cell<Option<Key>>,
    own_click: Cell<bool>,
    named: RefCell<Option<Named>>,
}

impl Nesting {
    /// Naming no control (and with no `onClick` of the app's), it is a plain view.
    fn idle(&self, dom: &mut Dom, idle: bool) {
        if let Some(root) = self.root.get().filter(|_| !self.own_click.get()) {
            dom.write_attr(root, &IDLE, idle.then(|| true.into()), D_PROPS | D_STYLE);
        }
    }
}

/// The `Nesting` of the label whose text it is.
static NESTING: AttrDef = AttrDef { name: "labelNesting", apply: |_, _| {} };

/// The text of a label holding a control: it picks the label's first control again as what it holds
/// changes.
static NESTING_TEXT: Kind = Kind { arrange: Some(renest), ..Kind::text("Text") };

/// Whether what `keys` stand for holds a region: what it holds may change.
fn changes(dom: &Dom, keys: &[Key]) -> bool {
    keys.iter().any(|&key| dom.get(key).is_some_and(|el| el.owner().is_some() || changes(dom, &el.children)))
}

fn renest(dom: &mut Dom, text: Key) {
    let Some(nesting) = dom.get(text).and_then(|el| el.attr(NESTING.name)).and_then(|value| value.get::<Rc<Nesting>>().cloned()) else {
        return;
    };
    let children = dom.get(text).map(|el| el.children.clone()).unwrap_or_default();
    let label = untrack(|| nesting.label.get());
    let before = nesting.named.borrow().clone();
    let next = first_control(dom, &children).map(|control| {
        let given = before.as_ref().is_some_and(|named| named.control == control && named.given)
            || dom.get(control).is_some_and(|el| el.app_id().is_none());
        let target = if given { format!("{label}/control") } else { dom.get(control).and_then(|el| el.app_id().map(|id| &**id).map(str::to_string)).unwrap_or_default() };
        Named { control, target, label: label.clone(), given }
    });
    if next == before {
        return;
    }
    if let Some(named) = &before {
        unname(&nesting.window, &named.target, &named.label);
        if named.given && next.as_ref().is_none_or(|next| next.control != named.control) {
            dom.rename(named.control, None);
        }
        labelled_in(dom, named.control);
        // A control built again in its place (a region's run, before its new elements take the old
        // ones over) took the labels of the id when it was built.
        let window = nesting.window.clone();
        let others: Vec<Key> = CONTROLS.with(|controls| {
            controls.borrow().iter().filter(|&(&control, known)| control != named.control && known.window == window).map(|(&control, _)| control).collect()
        });
        for control in others {
            if dom.get(control).and_then(|el| el.app_id()).is_some_and(|id| **id == *named.target) {
                labelled_in(dom, control);
            }
        }
    }
    if let Some(named) = &next {
        if named.given {
            dom.rename(named.control, Some(&named.target));
        }
        LABELS.with(|labels| labels.borrow_mut().entry((nesting.window.clone(), named.target.clone())).or_default().push(named.label.clone()));
        labelled_in(dom, named.control);
    }
    if before.is_some() != next.is_some() {
        nesting.idle(dom, next.is_none());
    }
    *nesting.named.borrow_mut() = next;
}

/// What a label's builder holds beside its element.
#[doc(hidden)]
#[derive(Default)]
pub struct LabelElementState {
    html_for: Option<Prop<String>>,
    required: Option<Prop<bool>>,
    children: Option<Node>,
}

tag!(LabelElement, "label", Kind { phrasing: true, ..Kind::block("label", "view") }, [HTML, LABEL], state = LabelElementState);

impl Html for LabelElement {}

props! {
    impl ElementProps<LabelElement> => LABEL {
        /// The id of the control it names.
        pub fn htmlFor(mut self, id: impl IntoProp<Prop<String>>) -> Self {
            self.state.html_for = Some(id.into_prop());
            self
        }

        /// " *" after its text.
        pub fn required(mut self, required: impl IntoProp<Prop<bool>>) -> Self {
            self.state.required = Some(required.into_prop());
            self
        }

        pub fn children(mut self, children: impl View) -> Self {
            if !self.is_kept() {
                self.state.children = Some(children.into_node());
            }
            self
        }
    }
}

/// A label: a Label holding its children, naming the control `htmlFor` names.
pub fn label(props: ElementProps<LabelElement>) -> Node {
    props.render(|root, state| {
        let LabelElementState { html_for, required, children } = state;
        let spread = Spread::new(root, |_| false);
        // Naming a control, it needs an id (TSX names it by its path): its own, else a new one.
        let mut id = spread.id();
        let mut label_id = || id.get_or_insert_with(|| Prop::Static(spread.own())).clone();
        // Without `htmlFor`, holding a control or what may give it one (a region), its text names its
        // first control as what it holds changes.
        let holds = html_for.is_none()
            && children.as_ref().is_some_and(|children| dom::with(|dom| first_control(dom, children.keys()).is_some() || changes(dom, children.keys())));
        let window = crate::api::current_window();
        let nesting = holds.then(|| {
            Rc::new(Nesting { label: label_id(), window: window.clone(), root: Cell::new(None), own_click: Cell::new(false), named: RefCell::new(None) })
        });
        if let Some(target) = html_for.clone() {
            let label = label_id();
            let dynamic = target.is_dynamic() || label.is_dynamic();
            let window = window.clone();
            let naming = move || name(&window, &target.get(), &label.get());
            if dynamic {
                effect(naming);
            } else {
                naming();
            }
        }
        let target: Option<Rc<dyn Fn() -> Option<String>>> = match (html_for, &nesting) {
            (Some(target), _) => Some(Rc::new(move || Some(untrack(|| target.get())))),
            (None, Some(nesting)) => {
                let nesting = nesting.clone();
                Some(Rc::new(move || nesting.named.borrow().as_ref().map(|named| named.target.clone())))
            }
            (None, None) => None,
        };
        let node = create(Label, |p| {
            spread.give(p.element(), |_| true);
            spread.look(p.element(), |own| own);
            let content = children.unwrap_or_else(Node::empty);
            let p = named(p, id).children(move || content);
            let p = match required {
                Some(required) => p.required(required),
                None => p,
            };
            match target {
                Some(target) => {
                    let own = dom::with(|dom| dom.handler(p.element().key(), ON_CLICK.name));
                    if let Some(nesting) = &nesting {
                        nesting.root.set(Some(p.element().key()));
                        nesting.own_click.set(own.is_some());
                    }
                    p.focusable(false).onClick(move |details: PointerDetails| {
                        if let Some(own) = &own {
                            ON_CLICK.call(own, details.clone());
                        }
                        if let Some(target) = target() {
                            activate(&window, &target, details);
                        }
                    })
                }
                None => p,
            }
        });
        spread.finish(None);
        if let Some(nesting) = nesting {
            nest(&node, nesting);
        }
        node
    })
}

/// The Label `node` built names its first control through its text (`NESTING_TEXT`), following a
/// reactive label id; no longer once it goes.
fn nest(node: &Node, nesting: Rc<Nesting>) {
    let Some(text) = dom::with(|dom| {
        let text = dom.get(*node.keys().first()?)?.children.first().copied()?;
        let children = dom.get(text)?.children.clone();
        if first_control(dom, &children).is_none() {
            nesting.idle(dom, true);
        }
        dom.get_mut(text)?.kind = ElKind::Element(&NESTING_TEXT);
        dom.set_attr(text, &NESTING, AttrValue::shared(nesting.clone()), D_TEXT);
        Some(text)
    }) else {
        return;
    };
    if let Prop::Dynamic(label) = nesting.label.clone() {
        effect(move || {
            label();
            dom::with(|dom| dom.mark(text, D_TEXT));
        });
    }
    if Owner::current().is_some() {
        on_cleanup(move || {
            if let Some(named) = nesting.named.take() {
                unname(&nesting.window, &named.target, &named.label);
                labelled(named.control);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn it_labels_the_control_html_for_names_and_a_click_activates_it() {
        let mut app = Headless::new(
            || {
                view! {
                    <Column>
                        <label id="agree-label" htmlFor="agree">"Agree"</label>
                        <input id="agree" type="checkbox" />
                        <input id="name" />
                        <label id="name-label" htmlFor="name" required>"Name"</label>
                        <label id="plain">"Plain"</label>
                    </Column>
                }
            },
            None,
        );
        assert_eq!(app.node("agree").unwrap().extra().labelled_by, ["agree-label"], "a control built after its label");
        assert_eq!(app.node("name").unwrap().extra().labelled_by, ["name-label"], "and before it");
        let label = app.node("agree-label").unwrap();
        assert_eq!(label.kind_name(), "pressable");
        assert_eq!(app.node("name-label").unwrap().children[0].text, "Name *");
        assert_eq!(app.node("plain").unwrap().kind_name(), "view", "naming nothing, it takes no clicks");
        let checked = |app: &mut Headless| app.node("agree").unwrap().extra().control.as_ref().and_then(|control| control.checked);
        assert_eq!(checked(&mut app), Some(false));
        app.fire(&[0, 0], "onClick", &[]).unwrap();
        assert_eq!(checked(&mut app), Some(true), "its click toggles the checkbox");
    }

    #[test]
    fn it_names_the_control_whose_id_it_names_now() {
        let id = signal(String::from("a"));
        let mut app = Headless::new(
            move || {
                view! {
                    <Column>
                        <label id="for-b" htmlFor="b">"B"</label>
                        <input id={move || id.get()} type="checkbox" />
                    </Column>
                }
            },
            None,
        );
        assert!(app.node("a").unwrap().extra().labelled_by.is_empty());
        id.set(String::from("b"));
        app.advance(std::time::Duration::ZERO);
        assert_eq!(app.node("b").unwrap().extra().labelled_by, ["for-b"], "its id changed to the one the label names");
        app.fire(&[0, 0], "onClick", &[]).unwrap();
        assert_eq!(app.node("b").unwrap().extra().control.as_ref().and_then(|control| control.checked), Some(true));
    }

    #[test]
    fn a_control_inside_it_without_an_id_is_named_after_it() {
        let label = signal(String::from("l1"));
        let mut app = Headless::new(
            move || {
                view! {
                    <Column>
                        <label id={move || label.get()}>"Agree " <input type="checkbox" /></label>
                        <label id="named">"Name " <input id="own" /></label>
                    </Column>
                }
            },
            None,
        );
        assert_eq!(app.node("l1/control").unwrap().extra().labelled_by, ["l1"]);
        assert_eq!(app.node("own").unwrap().extra().labelled_by, ["named"], "one with an id keeps it");
        label.set(String::from("l2"));
        app.advance(std::time::Duration::ZERO);
        assert!(app.node("l1/control").is_none());
        assert_eq!(app.node("l2/control").unwrap().extra().labelled_by, ["l2"], "its name follows the label's id");
    }

    #[test]
    fn it_names_its_first_control_as_its_children_change() {
        crate::elements::html_global::follows(
            vec![1, 2, 3],
            vec![3, 1],
            |items| view! { <label id="l"><For each={move || items.get()} key={|i: &i32| *i}>{|i: i32| view! { <input id={format!("item-{i}")} placeholder="nested" /> }}</For></label> },
            || view! { <label id="l"><input id="item-3" placeholder="nested" /><input id="item-1" placeholder="nested" /></label> },
        );
    }

    #[test]
    fn it_names_its_first_control_as_a_closure_builds_its_children_again() {
        crate::elements::html_global::follows(
            vec![1, 2, 3],
            vec![3, 1],
            |items| view! { <label id="l">{move || items.get().into_iter().map(|i: i32| view! { <input key={i} id={format!("item-{i}")} placeholder="nested" /> }).collect::<Vec<_>>()}</label> },
            || view! { <label id="l"><input id="item-3" placeholder="nested" /><input id="item-1" placeholder="nested" /></label> },
        );
    }

    #[test]
    fn a_control_it_gains_later_is_named_then() {
        let show = signal(false);
        let mut app = Headless::new(
            move || {
                view! {
                    <Column>
                        <label id="l">"Name " {move || show.get().then(|| view! { <input id="n" /> })}</label>
                        <label id="plain">"Plain"</label>
                    </Column>
                }
            },
            None,
        );
        assert_eq!(app.node("l").unwrap().kind_name(), "view", "naming nothing yet");
        show.set(true);
        app.advance(std::time::Duration::ZERO);
        assert_eq!(app.node("n").unwrap().extra().labelled_by, ["l"]);
        assert_eq!(app.node("l").unwrap().kind_name(), "pressable", "it names its control");
        show.set(false);
        app.advance(std::time::Duration::ZERO);
        assert_eq!(app.node("l").unwrap().kind_name(), "view");
        assert_eq!(app.node("plain").unwrap().kind_name(), "view");
    }

    #[test]
    fn its_own_id_and_html_for_follow_signals() {
        let (label, target) = (signal(String::from("l1")), signal(String::from("x")));
        let mut app = Headless::new(
            move || {
                view! {
                    <Column>
                        <label id={move || label.get()} htmlFor={move || target.get()}>"L"</label>
                        <input id="x" />
                        <input id="y" />
                    </Column>
                }
            },
            None,
        );
        assert_eq!(app.node("x").unwrap().extra().labelled_by, ["l1"]);
        label.set(String::from("l2"));
        app.advance(std::time::Duration::ZERO);
        assert_eq!(app.node("x").unwrap().extra().labelled_by, ["l2"], "its id changed");
        target.set(String::from("y"));
        app.advance(std::time::Duration::ZERO);
        assert!(app.node("x").unwrap().extra().labelled_by.is_empty(), "it names another control");
        assert_eq!(app.node("y").unwrap().extra().labelled_by, ["l2"]);
    }

    #[test]
    fn its_own_click_runs_before_the_controls_activation_and_a_disabled_control_stays() {
        let clicks = signal(0);
        let mut app = Headless::new(
            move || {
                view! {
                    <Column>
                        <label htmlFor="off" onClick={move |_| clicks.set(clicks.get_untracked() + 1)}>"Off"</label>
                        <input id="off" type="checkbox" disabled />
                    </Column>
                }
            },
            None,
        );
        app.fire(&[0, 0], "onClick", &[]).unwrap();
        assert_eq!(clicks.get_untracked(), 1);
        assert_eq!(app.node("off").unwrap().extra().control.as_ref().and_then(|control| control.checked), Some(false));
    }

    #[test]
    fn a_label_names_a_control_of_its_own_window_only() {
        use std::cell::RefCell;
        use std::rc::Rc;
        let handle = Rc::new(RefCell::new(None));
        let out = handle.clone();
        let mut app = Headless::new(
            move || {
                *out.borrow_mut() = Some(crate::api::use_app());
                view! { <label id="l" htmlFor="other">"Other"</label> }
            },
            None,
        );
        let handle = handle.borrow_mut().take().expect("the view ran");
        handle
            .open_window(
                || view! { <Column><input id="other" /><label id="l2" htmlFor="other">"Mine"</label></Column> },
                crate::api::OpenWindowOptions { id: Some("second".into()), ..Default::default() },
            )
            .unwrap();
        app.advance(std::time::Duration::ZERO);
        let labelled = crate::dom::with(|dom| {
            let el = dom.get(dom.key_in(Some("second"), "other")?)?;
            el.attr("labelledBy").and_then(|ids| ids.get::<Vec<String>>().cloned())
        });
        assert_eq!(labelled, Some(vec![String::from("l2")]));
    }
}
