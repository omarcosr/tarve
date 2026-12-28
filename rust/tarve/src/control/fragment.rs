//! `<Fragment>`: its children with no element of their own, as `<>..</>`. Its `key` tells it apart
//! among what a region or a list row builds, as TSX's `<Fragment key={id}>` does: when the region
//! runs again, the children of the fragment built with the same key keep their native nodes and
//! state, wherever it moved.
use crate::props::Children;
use crate::view::View;

#[tarve::component]
pub fn Fragment(children: Option<Children>) -> impl View {
    children
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Duration;

    /// A button counting its clicks in a signal of its own.
    #[component]
    fn Count() -> impl View {
        let count = signal(0);
        view! { <Button onClick={move |_| count.update(|n| *n += 1)}>{move || count.get()}</Button> }
    }

    /// Rows 1, 2, 3 of a region, each a fragment of a text and a `Count`, keyed by its row or not.
    fn fragments(keyed: bool) -> (Headless, Signal<Vec<i32>>) {
        let shared = Rc::new(Cell::new(None));
        let handle = shared.clone();
        let app = Headless::new(
            move || {
                let rows = signal(vec![1, 2, 3]);
                handle.set(Some(rows));
                view! {
                    <Column>
                        {move || rows.get().into_iter().map(|row| match keyed {
                            true => view! { <Fragment key={row}><Text>"row "{row}</Text><Count /></Fragment> },
                            false => view! { <Fragment><Text>"row "{row}</Text><Count /></Fragment> },
                        }).collect::<Vec<_>>()}
                    </Column>
                }
            },
            None,
        );
        (app, shared.get().expect("the rows"))
    }

    fn ids(app: &mut Headless) -> Vec<String> {
        (0..6)
            .map(|index| app.id_at(&[0, index]).expect("a row's node"))
            .collect()
    }

    fn texts(app: &mut Headless) -> Vec<String> {
        ids(app)
            .iter()
            .map(|id| app.node(id).expect("a node").text.clone())
            .collect()
    }

    /// `<Fragment key>`, as TSX's: built again in another order, its children keep their native
    /// nodes and their components' state by its key; without a key, by their place.
    #[test]
    fn a_keyed_fragments_children_move_with_its_key() {
        let (mut app, rows) = fragments(true);
        let before = ids(&mut app);
        app.fire(&[0, 5], "onClick", &[])
            .expect("a click on row 3's count");
        rows.set(vec![3, 1, 2]);
        app.advance(Duration::ZERO);
        let after = ids(&mut app);
        assert_eq!(
            after,
            [&before[4..6], &before[0..2], &before[2..4]].concat(),
            "the nodes went with their keys"
        );
        assert_eq!(texts(&mut app), ["row 3", "1", "row 1", "0", "row 2", "0"]);

        let (mut app, rows) = fragments(false);
        let before = ids(&mut app);
        app.fire(&[0, 5], "onClick", &[])
            .expect("a click on row 3's count");
        rows.set(vec![3, 1, 2]);
        app.advance(Duration::ZERO);
        assert_eq!(ids(&mut app), before, "unkeyed, the nodes stay by place");
        assert_eq!(texts(&mut app), ["row 3", "0", "row 1", "0", "row 2", "1"]);
    }
}
