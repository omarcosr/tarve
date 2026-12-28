//! Call sites as `create!` names them (`compile::site`), in the profile the tests are built in (a
//! fat-LTO release too): two tags are two sites, in a `macro_rules!` too; a tag in a loop or a
//! generic function is one.
#![cfg(feature = "testing")]

use std::cell::RefCell;
use std::fmt::Display;
use std::rc::Rc;
use tarve::prelude::*;
use tarve::testing::{Headless, sites_logged};

type Logged = Vec<(&'static str, u32, u32, usize, u64)>;

fn text<T: Display + 'static>(value: T) -> Node {
    view! { <Text>{value.to_string()}</Text> }.into_node()
}

macro_rules! pair {
    () => {
        view! { <Row><Text>"m1"</Text><Text>"m2"</Text></Row> }
    };
}

/// The sites `view` names as it builds.
fn logged<V: View + 'static>(view: impl FnOnce() -> V + 'static) -> Logged {
    let logged = Rc::new(RefCell::new(Vec::new()));
    let shared = logged.clone();
    let _app = Headless::new(
        move || {
            sites_logged(true);
            let view = view();
            *shared.borrow_mut() = sites_logged(false);
            view
        },
        None,
    );
    logged.take()
}

#[test]
fn each_tag_is_a_site_of_its_own() {
    let sites = logged(|| {
        view! {
            <Column>
                <Text>"a"</Text><Text>"b"</Text>
                {(0..3).map(|_| view! { <Text>"loop"</Text> }).collect::<Vec<_>>()}
                {text(1)}{text("x")}
                {pair!()}
                {pair!()}
            </Column>
        }
    });
    for (at, site) in sites.iter().enumerate() {
        println!(
            "{at:>2} {}:{}:{} location {:#x} place {:#018x}",
            site.0, site.1, site.2, site.3, site.4
        );
    }
    assert_eq!(
        sites.len(),
        14,
        "Column, a, b, 3 loop rows, 2 generic texts, 2 pairs of 3"
    );
    let id = |at: usize| (sites[at].3, sites[at].4);
    let place = |at: usize| (sites[at].0, sites[at].1, sites[at].2, sites[at].4);
    // Distinct tags: distinct sites, by where they are and by identity.
    let distinct = [0, 1, 2, 3, 6, 8, 9, 10, 11, 12, 13];
    for (n, &a) in distinct.iter().enumerate() {
        for &b in &distinct[n + 1..] {
            assert!(
                place(a) != place(b) && id(a) != id(b),
                "sites {a} and {b} share an identity: {:?} {:?}",
                sites[a],
                sites[b]
            );
        }
    }
    // A loop's tag: one site.
    assert!(id(3) == id(4) && id(4) == id(5));
    // A generic function's tag: one place; one identity unless its instances keep a location each.
    assert_eq!(place(6), place(7));
    println!("generic instances share a location: {}", id(6) == id(7));
    // One macro's two calls: the same tags, two sites each.
    assert!(sites[8].4 == sites[11].4 && sites[8].3 != sites[11].3);
}
