//! Live elements that move between nodes or lose the node they lay in, within a batch or across
//! batches (`Dom::settle`): every batch is one native takes (`Headless` refuses the rest).
use super::{KEPT, Key};
use crate::components::checkbox::tests::find;
use crate::components::tabs::shown;
use crate::prelude::*;
use crate::testing::Headless;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;
use tarve_native::host::{Command, Node as NativeNode, TreeMutation};

/// Whether what `app` sent since the last call made node `id` (else it moved, or stayed).
fn creates(app: &mut Headless, id: &str) -> bool {
    fn holds(node: &NativeNode, id: &str) -> bool {
        node.id == id || node.children.iter().any(|child| holds(child, id))
    }
    app.commands().iter().any(|command| match command {
        Command::Mutate { mutations } => mutations
            .iter()
            .any(|mutation| matches!(mutation, TreeMutation::Create { node } if holds(node, id))),
        Command::Update { root } => holds(root, id),
        _ => false,
    })
}

/// Whether box `id` holds node `m`.
fn holds_m(app: &mut Headless, id: &str) -> bool {
    let document = app.document();
    find(&document["root"], id).is_some_and(|node| find(node, "m").is_some())
}

/// `m`, an element built once; kept from disposal (`KEPT`, as a region keeping it marks it) when
/// `kept`.
fn element(kept: bool) -> Rc<Node> {
    let m = Rc::new(view! { <Text id="m">"m"</Text> });
    if kept {
        let key = m.keys()[0];
        super::with(|dom| dom.get_mut(key).expect("made").flags |= KEPT);
    }
    m
}

/// A region showing `m` while `now` holds.
fn showing_while(m: &Rc<Node>, now: impl Fn() -> bool + 'static) -> Node {
    let m = m.clone();
    shown(move || if now() { m.keys().to_vec() } else { Vec::new() })
}

/// Boxes `b0`, `b1`, `b2`, each showing `m` while `at` names it.
fn boxes() -> (Headless, Signal<usize>) {
    let slot = Rc::new(Cell::new(None));
    let handle = slot.clone();
    let mut app = Headless::new(
        move || {
            let at = signal(0);
            handle.set(Some(at));
            let m = element(false);
            let (a, b, c) = (
                showing_while(&m, move || at.get() == 0),
                showing_while(&m, move || at.get() == 1),
                showing_while(&m, move || at.get() == 2),
            );
            view! { <Column><Column id="b0">{a}</Column><Column id="b1">{b}</Column><Column id="b2">{c}</Column></Column> }
        },
        None,
    );
    app.commands();
    (app, slot.get().expect("built"))
}

/// Where `m` lies among `boxes`.
fn holders(app: &mut Headless) -> [bool; 3] {
    ["b0", "b1", "b2"].map(|id| holds_m(app, id))
}

/// Out of one box into another within a batch, both staying: a move, the node kept.
#[test]
fn an_element_moves_between_boxes_that_stay_within_a_batch() {
    let (mut app, at) = boxes();
    assert_eq!(holders(&mut app), [true, false, false]);
    for (to, shown) in [(1, [false, true, false]), (0, [true, false, false])] {
        at.set(to);
        app.advance(Duration::ZERO);
        assert!(!creates(&mut app, "m"), "moved, not made again");
        assert_eq!(holders(&mut app), shown);
    }
}

/// Moved twice before the flush: native sees one move, from where it was to where it is.
#[test]
fn an_element_moved_twice_in_one_batch_moves_once() {
    let (mut app, at) = boxes();
    at.set(1);
    at.set(2);
    app.advance(Duration::ZERO);
    assert!(!creates(&mut app, "m"), "moved, not made again");
    assert_eq!(holders(&mut app), [false, false, true]);
}

/// Kept by a region while the node it lies in is replaced (built again as another kind of box):
/// it moves out of the removed node into the new one.
#[test]
fn an_element_kept_while_its_parent_is_replaced_moves_into_the_new_one() {
    let slot = Rc::new(Cell::new(None));
    let handle = slot.clone();
    let mut app = Headless::new(
        move || {
            let flip = signal(false);
            let m = element(true);
            handle.set(Some((flip, m.keys()[0])));
            view! {
                <Column>
                    {move || {
                        let region = showing_while(&m, || true);
                        if flip.get() { view! { <Row id="row">{region}</Row> } } else { view! { <Column id="col">{region}</Column> } }
                    }}
                </Column>
            }
        },
        None,
    );
    let (flip, key): (Signal<bool>, Key) = slot.get().expect("built");
    app.commands();
    for (now, holder) in [(true, "row"), (false, "col"), (true, "row")] {
        flip.set(now);
        app.advance(Duration::ZERO);
        assert!(
            !creates(&mut app, "m"),
            "moved into the new box, not made again"
        );
        assert!(holds_m(&mut app, holder), "in {holder}");
    }
    super::with(|dom| dom.release(key));
}

/// Kept while the node it lay in went, and shown again in a later batch: native took its node
/// with that one, so it comes back as a new node.
#[test]
fn an_element_whose_node_went_with_its_parent_comes_back_as_a_new_one() {
    let slot = Rc::new(Cell::new(None));
    let handle = slot.clone();
    let mut app = Headless::new(
        move || {
            let on = signal(true);
            let m = element(true);
            handle.set(Some((on, m.keys()[0])));
            view! {
                <Column>
                    {move || on.get().then(|| {
                        let region = showing_while(&m, || true);
                        view! { <Column id="box">{region}</Column> }
                    })}
                </Column>
            }
        },
        None,
    );
    let (on, key): (Signal<bool>, Key) = slot.get().expect("built");
    app.commands();
    for _ in 0..2 {
        on.set(false);
        app.advance(Duration::ZERO);
        assert!(
            !app.document().to_string().contains("\"m\""),
            "gone with its box"
        );
        on.set(true);
        app.advance(Duration::ZERO);
        assert!(creates(&mut app, "m"), "a new node");
        assert!(holds_m(&mut app, "box"));
    }
    on.set(false);
    app.advance(Duration::ZERO);
    super::with(|dom| dom.release(key));
}
