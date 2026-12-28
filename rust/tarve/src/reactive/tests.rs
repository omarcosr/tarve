use super::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn counter() -> (Rc<Cell<u32>>, impl Fn() + Clone) {
    let runs = Rc::new(Cell::new(0));
    let count = runs.clone();
    (runs, move || count.set(count.get() + 1))
}

#[test]
fn signal_reads_and_writes() {
    let owner = Owner::root();
    owner.run(|| {
        let value = signal(1);
        assert_eq!(value.get(), 1);
        value.set(2);
        assert_eq!(value.get(), 2);
        value.update(|value| *value += 3);
        assert_eq!(value.with(|value| *value * 10), 50);
    });
    owner.dispose();
}

#[test]
fn an_equal_value_changes_nothing() {
    let owner = Owner::root();
    owner.run(|| {
        let value = signal(1);
        let (runs, bump) = counter();
        effect(move || {
            value.get();
            bump();
        });
        assert_eq!(runs.get(), 1);
        value.set(1);
        assert_eq!(runs.get(), 1);
        value.set(2);
        assert_eq!(runs.get(), 2);
    });
    owner.dispose();
}

#[test]
fn computeds_are_lazy_cached_and_glitch_free() {
    let owner = Owner::root();
    owner.run(|| {
        let a = signal(1);
        let (computes, bump) = counter();
        let double = computed(move || {
            bump();
            a.get() * 2
        });
        assert_eq!(computes.get(), 0, "nothing read it yet");
        let plus = computed(move || a.get() + 1);
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        effect(move || log.borrow_mut().push((double.get(), plus.get())));
        assert_eq!(computes.get(), 1);
        a.set(5);
        // The diamond runs the effect once, with both sides current.
        assert_eq!(*seen.borrow(), vec![(2, 2), (10, 6)]);
        assert_eq!(double.get(), 10);
        assert_eq!(computes.get(), 2, "cached between changes");
    });
    owner.dispose();
}

#[test]
fn a_computed_that_comes_out_equal_runs_nothing_below() {
    let owner = Owner::root();
    owner.run(|| {
        let a = signal(1);
        let parity = computed(move || a.get() % 2);
        let (runs, bump) = counter();
        effect(move || {
            parity.get();
            bump();
        });
        a.set(3);
        assert_eq!(runs.get(), 1);
        a.set(4);
        assert_eq!(runs.get(), 2);
    });
    owner.dispose();
}

#[test]
fn a_batch_runs_effects_once_after_it() {
    let owner = Owner::root();
    owner.run(|| {
        let a = signal(0);
        let b = signal(0);
        let (runs, bump) = counter();
        effect(move || {
            a.get();
            b.get();
            bump();
        });
        batch(|| {
            a.set(1);
            b.set(1);
            assert_eq!(runs.get(), 1, "nothing runs inside the batch");
        });
        assert_eq!(runs.get(), 2);
    });
    owner.dispose();
}

#[test]
fn untracked_reads_make_no_dependency() {
    let owner = Owner::root();
    owner.run(|| {
        let a = signal(0);
        let b = signal(0);
        let (runs, bump) = counter();
        effect(move || {
            a.get();
            untrack(|| b.get());
            b.get_untracked();
            bump();
        });
        b.set(1);
        assert_eq!(runs.get(), 1);
        a.set(1);
        assert_eq!(runs.get(), 2);
    });
    owner.dispose();
}

#[test]
fn an_effect_drops_dependencies_it_no_longer_reads() {
    let owner = Owner::root();
    owner.run(|| {
        let which = signal(true);
        let a = signal(0);
        let b = signal(0);
        let (runs, bump) = counter();
        effect(move || {
            if which.get() {
                a.get()
            } else {
                b.get()
            };
            bump();
        });
        which.set(false);
        assert_eq!(runs.get(), 2);
        a.set(1);
        assert_eq!(runs.get(), 2, "a is no longer read");
        b.set(1);
        assert_eq!(runs.get(), 3);
    });
    owner.dispose();
}

/// Rows that read one signal, made and dropped in turn as a list's rows are: dropping them looks
/// at a few entries of its observers per row, never the whole list, and only live ones run.
#[test]
fn rows_reading_one_signal_go_without_scanning_its_observers() {
    const ROWS: u64 = 2000;
    let before = live_nodes();
    let home = Owner::root();
    let value = home.run(|| signal(0));
    let (runs, bump) = counter();
    runtime::OBSERVERS_SCANNED.with(|scanned| scanned.set(0));
    for _ in 0..3 {
        let rows = Owner::root();
        rows.run(|| {
            for _ in 0..ROWS {
                let bump = bump.clone();
                effect(move || {
                    value.get();
                    bump();
                });
            }
        });
        rows.dispose();
    }
    let kept = Owner::root();
    kept.run(|| {
        let bump = bump.clone();
        effect(move || {
            value.get();
            bump();
        });
    });
    runs.set(0);
    value.set(1);
    assert_eq!(runs.get(), 1, "only the live effect runs");
    let scanned = runtime::OBSERVERS_SCANNED.with(Cell::get);
    assert!(
        scanned <= 4 * 3 * ROWS,
        "{scanned} entries looked at for {} rows",
        3 * ROWS
    );
    kept.dispose();
    home.dispose();
    assert_eq!(live_nodes(), before, "nothing leaks");
}

#[test]
fn cleanups_run_before_each_rerun_and_on_disposal_in_reverse() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let owner = Owner::root();
    let value = owner.run(|| {
        let value = signal(0);
        let log = log.clone();
        effect(move || {
            let n = value.get();
            let first = log.clone();
            let second = log.clone();
            on_cleanup(move || first.borrow_mut().push(format!("first {n}")));
            on_cleanup(move || second.borrow_mut().push(format!("second {n}")));
        });
        value
    });
    value.set(1);
    assert_eq!(*log.borrow(), ["second 0", "first 0"]);
    owner.dispose();
    assert_eq!(
        *log.borrow(),
        ["second 0", "first 0", "second 1", "first 1"]
    );
}

#[test]
fn disposing_an_owner_disposes_what_it_made() {
    let before = live_nodes();
    let owner = Owner::root();
    let (runs, bump) = counter();
    let value = owner.run(|| {
        let value = signal(0);
        let inner = Owner::new();
        inner.run(|| {
            effect(move || {
                value.get();
                bump();
            });
        });
        value
    });
    assert!(live_nodes() > before);
    owner.dispose();
    assert!(!value.is_alive());
    assert_eq!(live_nodes(), before, "nothing leaks");
    assert_eq!(runs.get(), 1);
}

#[test]
fn what_an_effect_run_made_goes_before_the_next_run() {
    let owner = Owner::root();
    owner.run(|| {
        let trigger = signal(0);
        let made = Rc::new(RefCell::new(Vec::<Signal<u32>>::new()));
        let keep = made.clone();
        effect(move || {
            trigger.get();
            keep.borrow_mut().push(signal(1));
        });
        trigger.set(1);
        let made = made.borrow();
        assert!(!made[0].is_alive(), "the first run's signal went with it");
        assert!(made[1].is_alive());
    });
    owner.dispose();
}

#[test]
fn context_flows_down_owners() {
    let owner = Owner::root();
    owner.run(|| {
        provide_context(7u32);
        let inner = Owner::new();
        inner.run(|| {
            assert_eq!(use_context::<u32>(), Some(7));
            provide_context(8u32);
            assert_eq!(use_context::<u32>(), Some(8));
        });
        assert_eq!(use_context::<u32>(), Some(7));
        assert_eq!(use_context::<i64>(), None);
    });
    owner.dispose();
}

#[test]
fn an_owner_catches_the_panics_of_later_runs() {
    let caught = Rc::new(RefCell::new(Vec::new()));
    let owner = Owner::root();
    let log = caught.clone();
    owner.on_error(move |error| {
        log.borrow_mut()
            .push(error.downcast_ref::<&str>().map(|text| text.to_string()));
        true
    });
    let value = owner.run(|| {
        let value = signal(0);
        effect(move || {
            if value.get() == 1 {
                panic!("boom");
            }
        });
        value
    });
    value.set(1);
    assert_eq!(*caught.borrow(), [Some("boom".to_string())]);
    value.set(2);
    owner.dispose();
}

#[test]
fn an_owner_nothing_used_goes_at_once() {
    let around = Owner::root();
    let idle = around.run(Owner::new);
    idle.run(|| ());
    assert!(idle.discard_idle());
    assert!(!idle.is_alive());
    let owning = around.run(Owner::new);
    owning.run(|| {
        effect(|| ());
    });
    assert!(!owning.discard_idle(), "it owns an effect");
    let taken = around.run(Owner::new);
    taken.run(Owner::current);
    assert!(
        !taken.discard_idle(),
        "something took it as the current owner"
    );
    let first = around.run(Owner::new);
    let _last = around.run(Owner::new);
    assert!(
        !first.discard_idle(),
        "only the last one made under its owner goes"
    );
    around.dispose();
    assert!(!owning.is_alive() && !taken.is_alive() && !first.is_alive());
}

/// What an owner held goes in the order disposing each thing would take, cleanups and the drops of
/// the values held alike (each one's own first); a value's drop may read signals.
#[test]
fn what_an_owner_held_goes_in_order_and_drops_outside_the_runtime() {
    struct Noted(&'static str, Rc<RefCell<Vec<String>>>, Signal<i32>);
    impl Drop for Noted {
        fn drop(&mut self) {
            let seen = self.2.get_untracked();
            self.1.borrow_mut().push(format!("{} ({seen})", self.0));
        }
    }
    let log = Rc::new(RefCell::new(Vec::new()));
    let home = Owner::root();
    let value = home.run(|| signal(7));
    let before = live_nodes();
    let around = Owner::root();
    around.run(|| {
        let _a = signal(Noted("a", log.clone(), value));
        Owner::new().run(|| {
            let noted = Noted("b's effect", log.clone(), value);
            effect(move || {
                let _keep = &noted;
                value.get();
            });
        });
        Owner::new().run(|| {
            let log = log.clone();
            on_cleanup(move || log.borrow_mut().push("c cleaned".into()));
        });
        let derived = computed(move || value.get() * 2);
        let noted = Noted("d's effect", log.clone(), value);
        effect(move || {
            let _keep = &noted;
            derived.get();
        });
        let _e = signal(Noted("e", log.clone(), value));
    });
    around.dispose();
    assert_eq!(
        *log.borrow(),
        [
            "a (7)",
            "b's effect (7)",
            "c cleaned",
            "d's effect (7)",
            "e (7)"
        ]
    );
    assert_eq!(live_nodes(), before);
    home.dispose();
}

#[test]
fn an_effect_that_writes_what_it_reads_settles() {
    let owner = Owner::root();
    owner.run(|| {
        let value = signal(0);
        effect(move || {
            if value.get() < 3 {
                value.update(|value| *value += 1);
            }
        });
        assert_eq!(value.get(), 3);
    });
    owner.dispose();
}

/// Disposing many of an owner's children, in any order, looks at each entry of its list a few
/// times in all (a search per disposal would look at half the list each time), and the rest still
/// go with it in the order they were made, their cleanups run once.
#[test]
fn disposing_children_in_any_order_scans_the_owner_list_linearly_and_keeps_its_order() {
    const N: usize = 10_000;
    let orders: [(&str, Vec<usize>); 3] = [
        ("first made first", (0..N / 2).collect()),
        ("last made first", (N / 2..N).rev().collect()),
        ("every third", (0..N).step_by(3).collect()),
    ];
    for (order, gone) in orders {
        let owner = Owner::root();
        let log = Rc::new(RefCell::new(Vec::new()));
        let child = |index: usize| {
            let log = log.clone();
            owner.run(|| {
                let child = Owner::new();
                child.run(|| on_cleanup(move || log.borrow_mut().push(index)));
                child
            })
        };
        let children: Vec<Owner> = (0..N).map(child).collect();
        runtime::OWNED_SCANNED.with(|scanned| scanned.set(0));
        for &index in &gone {
            children[index].dispose();
        }
        // New children list again, past the disposed ones.
        let later: Vec<Owner> = (N..2 * N).map(child).collect();
        let scanned = runtime::OWNED_SCANNED.with(Cell::get);
        assert!(
            scanned <= 6 * N as u64,
            "{order}: {scanned} entries looked at for {} disposals and {N} new children",
            gone.len()
        );
        assert_eq!(
            *log.borrow(),
            gone,
            "{order}: each disposed child ran its cleanup once"
        );
        log.borrow_mut().clear();
        owner.dispose();
        let went: std::collections::HashSet<usize> = gone.iter().copied().collect();
        let rest: Vec<usize> = (0..2 * N).filter(|index| !went.contains(index)).collect();
        assert_eq!(
            *log.borrow(),
            rest,
            "{order}: the rest go in the order they were made"
        );
        drop(later);
    }
}
