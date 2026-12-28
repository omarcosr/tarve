//! Random edits of a region's tree, several in one batch, checked as native checks each batch
//! (`Headless`) and against a fresh render of the same state (fixed seeds; `many_random_batches`
//! runs more), in the first window and in a second one `open_window` opened, the smallest cases
//! they found, and when the app's data a removal frees drops.
use super::{DOM, KEPT, Key, with};
use crate::prelude::*;
use crate::testing::Headless;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::time::Duration;

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

/// A random tree: boxes of three kinds, texts, ids from a pool of eight (`n0`..`n7`), an id bound
/// to a signal, nested regions switching on a signal, slots showing kept elements, a keyed list
/// (`List`, rows with ids; `Plain`, rows without, a bare text in each), portals, bare texts in
/// boxes (`Bare`; `Lead`, a box whose first text comes and goes), a box whose native kind follows
/// a signal (`Turn`, a ButtonGroup's orientation, the other signal in the second window).
#[derive(Clone, Debug, PartialEq)]
enum T {
    Boxed(u8, Option<u8>, Vec<T>),
    Leaf(Option<u8>, u8),
    Renamed(u8, u8),
    Inner(u8, Vec<T>, Vec<T>),
    Slot(u8),
    List,
    Plain,
    Portal(Vec<T>),
    Bare(u8),
    Lead(u8, u8, Vec<T>),
    Turn(u8, Vec<T>),
}

/// What a run's app holds besides its tree: kept elements moving between its slots, a second
/// window showing the same tree (its own elements and kept elements, or the first's kept elements
/// moving between both windows, `shared`), opening and closing in the batches.
#[derive(Clone, Copy)]
struct Mix {
    slots: bool,
    windows: bool,
    shared: bool,
}

struct Gen {
    rng: Rng,
    free: Vec<u8>,
    slots: u8,
    list: bool,
    plain: bool,
    mix: Mix,
}

impl Gen {
    fn take_id(&mut self) -> Option<u8> {
        if self.free.is_empty() || !self.rng.chance(45) {
            return None;
        }
        let at = self.rng.below(self.free.len() as u64) as usize;
        Some(self.free.swap_remove(at))
    }

    fn items(&mut self, depth: u32) -> Vec<T> {
        let count = self.rng.below(4) as usize;
        (0..count).map(|_| self.item(depth)).collect()
    }

    fn item(&mut self, depth: u32) -> T {
        let pick = if depth == 0 { 99 } else { self.rng.below(16) };
        match pick {
            0..=3 => {
                let id = self.take_id();
                let kind = self.rng.below(3) as u8;
                T::Boxed(kind, id, self.items(depth - 1))
            }
            4 | 5 => {
                let which = self.rng.below(2) as u8;
                let a = self.items(depth - 1);
                let b = self.items(depth - 1);
                T::Inner(which, a, b)
            }
            6 if self.mix.slots && self.slots < 4 => {
                self.slots += 1;
                T::Slot(self.slots - 1)
            }
            7 if !self.list => {
                self.list = true;
                T::List
            }
            8 if self.free.len() >= 2 => {
                let a = self.free.swap_remove(0);
                let b = self.free.swap_remove(0);
                T::Renamed(a, b)
            }
            9 => T::Portal(self.items(depth - 1)),
            10 if !self.plain => {
                self.plain = true;
                T::Plain
            }
            11 => T::Bare(self.rng.below(4) as u8),
            12 => {
                let which = self.rng.below(2) as u8;
                let value = self.rng.below(4) as u8;
                T::Lead(which, value, self.items(depth - 1))
            }
            13 => T::Turn(self.rng.below(2) as u8, self.items(depth - 1)),
            _ => {
                let id = self.take_id();
                T::Leaf(id, self.rng.below(4) as u8)
            }
        }
    }
}

fn tree_of(seed: u64, mix: Mix) -> Vec<T> {
    Gen {
        rng: Rng::new(seed),
        free: (0..8).collect(),
        slots: 0,
        list: false,
        plain: false,
        mix,
    }
    .items(3)
}

/// Kept elements `m0`..`m3` of each window, or of the first shown in both (`Mix::shared`); `m0` is a
/// box holding a slot of its own (`NESTED`).
const POOL: usize = 4;
const NESTED: u8 = 4;
/// The slots of the second window showing the first's kept elements are 5..=8.
const SECOND: u8 = 5;

/// Where each kept element shows for `seed`: a slot of the tree (0..=3), inside `m0` (4), a slot of
/// the second window's tree (5..=8, `shared`), else none.
fn placement(seed: u64, shared: bool) -> [u8; POOL] {
    let mut rng = Rng::new(seed ^ 0x5bd1_e995);
    let mut place = [9u8; POOL];
    place[0] = match rng.below(if shared { 10 } else { 6 }) {
        n @ 0..=3 => n as u8,
        n @ 4..=7 if shared => n as u8 + 1,
        _ => 9,
    };
    for at in place.iter_mut().skip(1) {
        *at = rng.below(if shared { 11 } else { 7 }) as u8;
    }
    place
}

fn assigned(seed: u64, shared: bool, slot: u8, keys: &[Option<Key>]) -> Vec<Key> {
    let place = placement(seed, shared);
    let mut shown: Vec<Key> = (0..POOL)
        .filter(|&i| place[i] == slot)
        .filter_map(|i| keys[i])
        .collect();
    if seed & 2 != 0 {
        shown.reverse();
    }
    shown
}

#[derive(Clone)]
struct Ctx {
    seed: Signal<u64>,
    inner: [Signal<bool>; 2],
    order: Signal<Vec<u8>>,
    keys: Rc<RefCell<Vec<Option<Key>>>>,
    _nodes: Rc<Vec<Node>>,
    /// The tree builds in the second window.
    second: bool,
    /// Both windows show the first's kept elements.
    shared: bool,
}

fn build(items: &[T], ctx: &Ctx) -> Vec<Node> {
    items.iter().map(|item| build_one(item, ctx)).collect()
}

fn build_one(item: &T, ctx: &Ctx) -> Node {
    match item {
        T::Boxed(kind, id, kids) => {
            let kids = build(kids, ctx);
            match (*kind, id.map(|n| format!("n{n}"))) {
                (0, None) => view! { <Column>{kids}</Column> }.into_node(),
                (0, Some(id)) => view! { <Column id={id}>{kids}</Column> }.into_node(),
                (1, None) => view! { <Row>{kids}</Row> }.into_node(),
                (1, Some(id)) => view! { <Row id={id}>{kids}</Row> }.into_node(),
                (_, None) => view! { <div>{kids}</div> }.into_node(),
                (_, Some(id)) => view! { <div id={id}>{kids}</div> }.into_node(),
            }
        }
        T::Leaf(id, value) => match id {
            None => view! { <Text>{format!("x{value}")}</Text> }.into_node(),
            Some(n) => {
                view! { <Text id={format!("n{n}")}>{format!("x{value}")}</Text> }.into_node()
            }
        },
        T::Renamed(a, b) => {
            let (on, a, b) = (ctx.inner[0], *a, *b);
            view! { <Text id={move || if on.get() { format!("n{a}") } else { format!("n{b}") }}>"r"</Text> }.into_node()
        }
        T::Inner(which, a, b) => {
            let (on, a, b, ctx) = (
                ctx.inner[*which as usize],
                a.clone(),
                b.clone(),
                ctx.clone(),
            );
            view! { <Column>{move || {
                let kids = build(if on.get() { &a } else { &b }, &ctx);
                view! { <Row>{kids}</Row> }
            }}</Column> }
            .into_node()
        }
        T::Slot(slot) => {
            let (seed, keys, shared) = (ctx.seed, ctx.keys.clone(), ctx.shared);
            let slot = if ctx.second && shared {
                slot + SECOND
            } else {
                *slot
            };
            crate::components::tabs::shown(move || {
                assigned(seed.get(), shared, slot, &keys.borrow())
            })
        }
        T::List => {
            let order = ctx.order;
            view! { <Column><For each={move || order.get()} key={|k: &u8| *k}>{|k: u8| view! { <Text id={format!("k{k}")}>{format!("row {k}")}</Text> }}</For></Column> }
                .into_node()
        }
        T::Plain => {
            let order = ctx.order;
            view! { <Column><For each={move || order.get()} key={|k: &u8| *k}>{|k: u8| view! { <Row>{format!("p{k}")}<Text>{format!("row {k}")}</Text></Row> }}</For></Column> }
                .into_node()
        }
        T::Portal(kids) => {
            let kids = build(kids, ctx);
            view! { <Portal>{kids}</Portal> }.into_node()
        }
        T::Bare(value) => format!("b{value}").into_node(),
        T::Lead(which, value, kids) => {
            let (on, value) = (ctx.inner[*which as usize], *value);
            let kids = build(kids, ctx);
            view! { <Row>{move || on.get().then(|| format!("q{value}"))}{format!("p{value}")}{kids}</Row> }.into_node()
        }
        T::Turn(which, kids) => {
            let on = ctx.inner[(*which as usize + usize::from(ctx.second)) % 2];
            let kids = build(kids, ctx);
            view! { <ButtonGroup orientation={move || if on.get() { "vertical" } else { "horizontal" }.to_string()}>{kids}</ButtonGroup> }.into_node()
        }
    }
}

fn kept(node: Node) -> Node {
    let key = node.keys()[0];
    with(|dom| dom.get_mut(key).expect("made").flags |= KEPT);
    node
}

#[derive(Clone, Debug, PartialEq)]
struct State {
    seed: u64,
    tree: Rc<Vec<T>>,
    inner: [bool; 2],
    order: Vec<u8>,
    /// The second window is open (`Mix::windows`).
    second: bool,
}

/// What a run changes the app through: its signals, the kept elements, and the second window.
#[derive(Clone)]
struct Handles {
    seed: Signal<u64>,
    tree: Signal<Rc<Vec<T>>>,
    inner: [Signal<bool>; 2],
    order: Signal<Vec<u8>>,
    /// The first window's kept elements.
    keys: Rc<RefCell<Vec<Option<Key>>>>,
    /// Opens the second window (`Mix::windows`).
    open: Option<Rc<dyn Fn()>>,
    /// The second window's own kept elements (not `Mix::shared`), freed as it closes.
    side: Rc<RefCell<Vec<Option<Key>>>>,
}

impl Handles {
    fn release(&self) {
        release(&self.keys);
        release(&self.side);
    }
}

/// Kept elements `m0`..`m3` of the window building now; odd ones carry no app id (their native ids
/// are their keys'), nor does `m0`.
fn kept_pool(seed: Signal<u64>, shared: bool, keys: &Rc<RefCell<Vec<Option<Key>>>>) -> Vec<Node> {
    let mut nodes = Vec::new();
    for i in 1..POOL {
        let node = if i % 2 == 1 {
            kept(view! { <Text>{format!("m{i}")}</Text> }.into_node())
        } else {
            kept(view! { <Text id={format!("m{i}")}>{format!("m{i}")}</Text> }.into_node())
        };
        keys.borrow_mut()[i] = Some(node.keys()[0]);
        nodes.push(node);
    }
    let nested = keys.clone();
    let slot = crate::components::tabs::shown(move || {
        assigned(seed.get(), shared, NESTED, &nested.borrow())
    });
    let holder = kept(view! { <Column>{slot}</Column> }.into_node());
    keys.borrow_mut()[0] = Some(holder.keys()[0]);
    nodes.push(holder);
    nodes
}

fn app_of(start: State, mix: Mix) -> (Headless, Handles) {
    let out: Rc<RefCell<Option<(crate::AppHandle, Handles)>>> = Rc::default();
    let shared = out.clone();
    let mut app = Headless::new(
        move || {
            let seed = signal(start.seed);
            let tree = signal(start.tree.clone());
            let inner = [signal(start.inner[0]), signal(start.inner[1])];
            let order = signal(start.order.clone());
            let keys: Rc<RefCell<Vec<Option<Key>>>> = Rc::new(RefCell::new(vec![None; POOL]));
            let nodes = if mix.slots {
                kept_pool(seed, mix.shared, &keys)
            } else {
                Vec::new()
            };
            let handles = Handles {
                seed,
                tree,
                inner,
                order,
                keys: keys.clone(),
                open: None,
                side: Rc::default(),
            };
            *shared.borrow_mut() = Some((crate::use_app(), handles));
            region(
                tree,
                Ctx {
                    seed,
                    inner,
                    order,
                    keys,
                    _nodes: Rc::new(nodes),
                    second: false,
                    shared: mix.shared,
                },
            )
        },
        None,
    );
    let (opener, mut handles) = out.borrow_mut().take().expect("built");
    if mix.windows {
        let (seed, tree, inner, order) = (handles.seed, handles.tree, handles.inner, handles.order);
        let (keys, side) = (handles.keys.clone(), handles.side.clone());
        handles.open = Some(Rc::new(move || {
            // Its own kept elements, made in it, unless it shows the first's.
            let own: Rc<RefCell<Vec<Option<Key>>>> = Rc::new(RefCell::new(vec![None; POOL]));
            let held = if mix.shared {
                keys.clone()
            } else {
                own.clone()
            };
            let view = move || {
                let nodes = if mix.slots && !mix.shared {
                    kept_pool(seed, false, &held)
                } else {
                    Vec::new()
                };
                region(
                    tree,
                    Ctx {
                        seed,
                        inner,
                        order,
                        keys: held,
                        _nodes: Rc::new(nodes),
                        second: true,
                        shared: mix.shared,
                    },
                )
                .into_node()
            };
            let options = crate::OpenWindowOptions {
                id: Some("second".into()),
                ..crate::OpenWindowOptions::default()
            };
            opener
                .open_window(view, options)
                .expect("the second window opens");
            side.borrow_mut().clone_from(&own.borrow());
        }));
        if start.second {
            (handles.open.as_ref().expect("two windows"))();
            app.advance(Duration::ZERO);
        }
    }
    (app, handles)
}

/// The tree `tree` gives, built again as it changes.
fn region(tree: Signal<Rc<Vec<T>>>, ctx: Ctx) -> impl View {
    view! { <Column>{move || {
        let now = tree.get();
        let kids = build(&now, &ctx);
        view! { <Column>{kids}</Column> }
    }}</Column> }
}

/// What the app shows: the first window's document, and the second window's tree if it has one.
fn shown(app: &mut Headless, mix: Mix) -> Value {
    let first = blank(app.document());
    if !mix.windows {
        return first;
    }
    let second = app.window_root("second").map(blank).unwrap_or(Value::Null);
    serde_json::json!({ "first": first, "second": second })
}

/// One change a batch makes, in the order the batch makes it (the order effects run in follows it).
#[derive(Clone, Debug)]
enum Edit {
    Tree(u64, Rc<Vec<T>>),
    Inner(usize, bool),
    Order(Vec<u8>),
    /// The second window opens, or closes (native's close arrives as the batch ends, `commit`).
    Window(bool),
}

impl Edit {
    fn on(&self, handles: &Handles, state: &mut State) {
        match self {
            Edit::Tree(now, items) => {
                (state.seed, state.tree) = (*now, items.clone());
                handles.seed.set(*now);
                handles.tree.set(items.clone());
            }
            Edit::Inner(i, on) => {
                state.inner[*i] = *on;
                handles.inner[*i].set(*on);
            }
            Edit::Order(now) => {
                state.order = now.clone();
                handles.order.set(now.clone());
            }
            Edit::Window(open) => {
                state.second = *open;
                if *open {
                    (handles.open.as_ref().expect("two windows"))();
                } else {
                    release(&handles.side);
                }
            }
        }
    }
}

/// Ends a batch made: with native's close of the second window when the batch closed it.
fn commit(app: &mut Headless, batch: &[Edit]) {
    if batch.iter().any(|edit| matches!(edit, Edit::Window(false))) {
        app.send_to("second", tarve_native::host::Event::Closed);
    }
    app.advance(Duration::ZERO);
}

/// Whether native refuses a batch of a fresh app at `start` making `batches`: its reason.
fn fails(start: &State, batches: &[Vec<Edit>], mix: Mix) -> Option<String> {
    let (mut app, handles) = catch_unwind(AssertUnwindSafe(|| app_of(start.clone(), mix))).ok()?;
    let mut state = start.clone();
    let result = catch_unwind(AssertUnwindSafe(|| {
        for batch in batches {
            for edit in batch {
                edit.on(&handles, &mut state);
            }
            commit(&mut app, batch);
        }
    }));
    handles.release();
    let _ = catch_unwind(AssertUnwindSafe(move || drop(app)));
    result
        .err()
        .map(|error| message(&*error))
        .filter(|text| text.contains("would refuse"))
}

/// Smaller trees: a node left out, a box or region replaced by what it holds, an id left out.
fn variants(items: &[T]) -> Vec<Vec<T>> {
    let mut out = Vec::new();
    for i in 0..items.len() {
        let mut fewer = items.to_vec();
        fewer.remove(i);
        out.push(fewer);
        let with = |item: T| {
            let mut changed = items.to_vec();
            changed[i] = item;
            changed
        };
        match &items[i] {
            T::Boxed(kind, id, kids) => {
                let mut spliced = items.to_vec();
                spliced.splice(i..=i, kids.iter().cloned());
                out.push(spliced);
                if id.is_some() {
                    out.push(with(T::Boxed(*kind, None, kids.clone())));
                }
                for sub in variants(kids) {
                    out.push(with(T::Boxed(*kind, *id, sub)));
                }
            }
            T::Inner(which, a, b) => {
                for kids in [a, b] {
                    let mut spliced = items.to_vec();
                    spliced.splice(i..=i, kids.iter().cloned());
                    out.push(spliced);
                }
                for sub in variants(a) {
                    out.push(with(T::Inner(*which, sub, b.clone())));
                }
                for sub in variants(b) {
                    out.push(with(T::Inner(*which, a.clone(), sub)));
                }
            }
            T::Portal(kids) => {
                let mut spliced = items.to_vec();
                spliced.splice(i..=i, kids.iter().cloned());
                out.push(spliced);
                for sub in variants(kids) {
                    out.push(with(T::Portal(sub)));
                }
            }
            T::Lead(_, _, kids) | T::Turn(_, kids) => {
                let mut spliced = items.to_vec();
                spliced.splice(i..=i, kids.iter().cloned());
                out.push(spliced);
                for sub in variants(kids) {
                    out.push(with(match &items[i] {
                        T::Lead(which, value, _) => T::Lead(*which, *value, sub),
                        T::Turn(which, _) => T::Turn(*which, sub),
                        _ => unreachable!(),
                    }));
                }
            }
            T::Leaf(Some(_), value) => out.push(with(T::Leaf(None, *value))),
            T::Renamed(..) => out.push(with(T::Leaf(None, 0))),
            _ => {}
        }
    }
    out
}

/// The batches up to a refused one from a fresh app, shrunk while native still refuses one of
/// them: fewer batches, fewer changes in each, smaller trees.
fn shrink(start: State, batches: Vec<Vec<Edit>>, mix: Mix) -> String {
    // Quiet on this thread only: tests running beside it still say why they fail.
    let hook = std::sync::Arc::new(std::panic::take_hook());
    let (others, quiet) = (hook.clone(), std::thread::current().id());
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().id() != quiet {
            others(info);
        }
    }));
    let (mut start, mut batches) = (start, batches);
    let mut error = fails(&start, &batches, mix);
    // Smaller cases native refuses for the same reason (its words, the ids left out).
    let reason = |text: &str| -> String {
        let refusal = text
            .split("would refuse: ")
            .nth(1)
            .unwrap_or(text)
            .lines()
            .next()
            .unwrap_or("");
        refusal
            .split(' ')
            .filter(|word| !word.chars().any(|c| c.is_ascii_digit()))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let first = error.as_deref().map(reason);
    let mut budget = 4000usize;
    if error.is_some() {
        'shrinking: loop {
            let mut candidates: Vec<(State, Vec<Vec<Edit>>)> = Vec::new();
            for at in 0..batches.len() {
                if batches.len() > 1 {
                    let mut fewer = batches.clone();
                    fewer.remove(at);
                    candidates.push((start.clone(), fewer));
                }
                for edit in 0..batches[at].len() {
                    if batches[at].len() > 1 {
                        let mut fewer = batches.clone();
                        fewer[at].remove(edit);
                        candidates.push((start.clone(), fewer));
                    }
                    if let Edit::Tree(seed, items) = &batches[at][edit] {
                        for tree in variants(items) {
                            let mut smaller = batches.clone();
                            smaller[at][edit] = Edit::Tree(*seed, Rc::new(tree));
                            candidates.push((start.clone(), smaller));
                        }
                    }
                }
            }
            for tree in variants(&start.tree) {
                candidates.push((
                    State {
                        tree: Rc::new(tree),
                        ..start.clone()
                    },
                    batches.clone(),
                ));
            }
            for (smaller_start, smaller) in candidates {
                if budget == 0 {
                    break 'shrinking;
                }
                budget -= 1;
                if let Some(refused) = fails(&smaller_start, &smaller, mix)
                    .filter(|refused| Some(reason(refused)) == first)
                {
                    (start, batches, error) = (smaller_start, smaller, Some(refused));
                    continue 'shrinking;
                }
            }
            break;
        }
    }
    drop(std::panic::take_hook());
    std::panic::set_hook(Box::new(move |info| hook(info)));
    match error {
        Some(error) => {
            let shown: String = batches
                .iter()
                .map(|batch| format!("  then {batch:?}\n"))
                .collect();
            format!(
                "  from a fresh app, the fewest batches found:\n  start {:?} inner {:?} order {:?} seed {}\n{shown}  {error}",
                start.tree, start.inner, start.order, start.seed
            )
        }
        None => "  not refused from a fresh app making the same batches".into(),
    }
}

fn release(keys: &Rc<RefCell<Vec<Option<Key>>>>) {
    with(|dom| {
        for key in keys.borrow().iter().flatten() {
            dom.release(*key);
        }
    });
}

fn order_of(rng: &mut Rng) -> Vec<u8> {
    let mut all: Vec<u8> = (0..5).collect();
    for i in (1..all.len()).rev() {
        let j = rng.below(i as u64 + 1) as usize;
        all.swap(i, j);
    }
    all.truncate(rng.below(6) as usize);
    all
}

fn message(error: &(dyn std::any::Any + Send)) -> String {
    let text = error
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| error.downcast_ref::<&str>().map(|text| text.to_string()))
        .unwrap_or_default();
    text.chars().take(1500).collect()
}

/// The document with every generated id blanked.
fn blank(mut value: Value) -> Value {
    fn walk(value: &mut Value) {
        match value {
            Value::String(text) if super::id::key_of(text).is_some() => text.clear(),
            Value::Array(items) => items.iter_mut().for_each(walk),
            Value::Object(fields) => fields.values_mut().for_each(walk),
            _ => {}
        }
    }
    walk(&mut value);
    value
}

fn difference(want: &Value, got: &Value, at: String) -> String {
    match (want, got) {
        (Value::Object(a), Value::Object(b)) => a
            .keys()
            .chain(b.keys())
            .find(|key| a.get(*key) != b.get(*key))
            .map_or(at.clone(), |key| {
                difference(
                    a.get(key).unwrap_or(&Value::Null),
                    b.get(key).unwrap_or(&Value::Null),
                    format!("{at}.{key}"),
                )
            }),
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => a
            .iter()
            .zip(b)
            .position(|(a, b)| a != b)
            .map_or(at.clone(), |index| {
                difference(&a[index], &b[index], format!("{at}[{index}]"))
            }),
        _ => {
            let short = |value: &Value| value.to_string().chars().take(400).collect::<String>();
            format!("{at}: want {} got {}", short(want), short(got))
        }
    }
}

/// The ids of the nodes the batches of the first window in `commands` made.
fn created_ids(commands: &[tarve_native::host::Command]) -> Vec<String> {
    use tarve_native::host::{Command, Node as NativeNode, TreeMutation};
    fn walk(node: &NativeNode, out: &mut Vec<String>) {
        out.push(node.id.clone());
        node.children.iter().for_each(|child| walk(child, out));
    }
    let mut out = Vec::new();
    for command in commands {
        if let Command::Mutate { mutations } = command {
            for mutation in mutations {
                if let TreeMutation::Create { node } = mutation {
                    walk(node, &mut out);
                }
            }
        }
    }
    out
}

/// The native ids of the kept elements on the first window's screen.
fn kept_shown(app: &mut Headless, keys: &Rc<RefCell<Vec<Option<Key>>>>) -> Vec<String> {
    fn holds(value: &Value, id: &str) -> bool {
        match value {
            Value::Object(fields) => {
                fields.get("id").and_then(Value::as_str) == Some(id)
                    || fields.values().any(|value| holds(value, id))
            }
            Value::Array(items) => items.iter().any(|value| holds(value, id)),
            _ => false,
        }
    }
    let document = app.document();
    let ids: Vec<String> = with(|dom| {
        keys.borrow()
            .iter()
            .flatten()
            .map(|key| dom.wire_id(*key))
            .collect()
    });
    ids.into_iter()
        .filter(|id| holds(&document["root"], id))
        .collect()
}

/// Runs `runs` random apps for `steps` batches each, with kept elements if `slots`, every odd run
/// with a second window (every other one of those showing the first's kept elements); what failed
/// (a refused batch, a kept element on the first window's screen before and after a batch made
/// again, a document unlike a fresh render's, a different count of live elements), the first per
/// run.
fn differential(slots: bool, runs: std::ops::Range<u64>, steps: usize) -> Vec<String> {
    let mut failures = Vec::new();
    for run in runs {
        let mix = Mix {
            slots,
            windows: run % 2 == 1,
            shared: slots && run % 4 == 3,
        };
        let mut rng = Rng::new(run.wrapping_mul(7919).wrapping_add(17));
        let first = rng.next();
        let start = State {
            seed: first,
            tree: Rc::new(tree_of(first, mix)),
            inner: [rng.chance(50), rng.chance(50)],
            order: order_of(&mut rng),
            second: mix.windows,
        };
        let (mut app, handles) = app_of(start.clone(), mix);
        let mut now = start.clone();
        let mut batches: Vec<Vec<Edit>> = Vec::new();
        let mut seen: Vec<(State, Value, usize, Vec<&'static str>)> = Vec::new();
        let (mut failed, mut remade) = (None, None);
        let _ = app.commands();
        let mut kept_before = kept_shown(&mut app, &handles.keys);
        for step in 0..steps {
            let (mut did, mut batch, mut window) = (Vec::new(), Vec::new(), false);
            for _ in 0..=rng.below(3) {
                let edit = match rng.below(if mix.windows { 6 } else { 5 }) {
                    0 | 1 => {
                        let seed = rng.next();
                        did.push("tree");
                        Edit::Tree(seed, Rc::new(tree_of(seed, mix)))
                    }
                    2 | 3 => {
                        let i = rng.below(2) as usize;
                        did.push(if i == 0 { "inner0" } else { "inner1" });
                        Edit::Inner(i, !now.inner[i])
                    }
                    5 if !window => {
                        window = true;
                        did.push(if now.second { "close" } else { "open" });
                        Edit::Window(!now.second)
                    }
                    _ => {
                        did.push("order");
                        Edit::Order(order_of(&mut rng))
                    }
                };
                edit.on(&handles, &mut now);
                batch.push(edit);
            }
            batches.push(batch);
            let batch = batches.last().expect("pushed");
            match catch_unwind(AssertUnwindSafe(|| {
                commit(&mut app, batch);
                shown(&mut app, mix)
            })) {
                Ok(document) => {
                    let made = created_ids(&app.commands());
                    let kept_after = kept_shown(&mut app, &handles.keys);
                    let again: Vec<&String> = kept_before
                        .iter()
                        .filter(|id| kept_after.contains(id) && made.contains(id))
                        .collect();
                    if !again.is_empty() {
                        remade = Some(format!(
                            "run {run} step {step} {did:?}: kept elements on screen before and after made again: {again:?}\n  start {:?} inner {:?} order {:?}\n  batches {batches:?}",
                            start.tree, start.inner, start.order
                        ));
                        break;
                    }
                    kept_before = kept_after;
                    seen.push((now.clone(), document, crate::testing::live_elements(), did));
                }
                Err(error) => {
                    failed = Some(format!(
                        "run {run} step {step} {did:?}: {}",
                        message(&*error)
                    ));
                    break;
                }
            }
        }
        handles.release();
        let _ = catch_unwind(AssertUnwindSafe(move || drop(app)));
        if let Some(failed) = failed {
            failures.push(format!("{failed}\n{}", shrink(start, batches, mix)));
            continue;
        }
        if let Some(remade) = remade {
            failures.push(remade);
            continue;
        }
        for (step, (state, got, live, did)) in seen.into_iter().enumerate() {
            let fresh = catch_unwind(AssertUnwindSafe(|| {
                let (mut fresh, handles) = app_of(state.clone(), mix);
                let document = shown(&mut fresh, mix);
                let count = crate::testing::live_elements();
                handles.release();
                drop(fresh);
                (document, count)
            }));
            match fresh {
                Ok((want, count)) if want == got && count == live => {}
                Ok((want, _)) if want != got => {
                    failures.push(format!(
                        "run {run} step {step} {did:?} seed {}: unlike a fresh render at {}",
                        state.seed,
                        difference(&want, &got, "document".into())
                    ));
                    break;
                }
                Ok((_, count)) => {
                    failures.push(format!("run {run} step {step} {did:?} seed {}: {live} live elements, a fresh render holds {count}", state.seed));
                    break;
                }
                Err(error) => {
                    failures.push(format!(
                        "run {run} step {step}: the fresh render panicked: {}",
                        message(&*error)
                    ));
                    break;
                }
            }
        }
    }
    failures
}

/// Random edits of a region's tree (boxes changing kind, ids moving between elements and kinds, an
/// id bound to a signal, nested regions, a keyed list, portals), several in one batch, in one
/// window and in two: native takes every batch and the documents equal a fresh render's.
#[test]
fn random_region_edits_in_one_batch_match_a_fresh_render() {
    let failures = differential(false, 0..16, 25);
    assert!(
        failures.is_empty(),
        "{} of 16 runs failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The same with kept elements moving between slots of the tree (their parents removed, built
/// again, nested in a kept box that moves itself) in the same batches.
#[test]
fn random_moves_of_kept_elements_match_a_fresh_render() {
    let failures = differential(true, 100..116, 25);
    assert!(
        failures.is_empty(),
        "{} of 16 runs failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// A kind change sends the window whole in the batch where a kept element left its list: the
/// element goes with the old tree, and shows anew where the next batch puts it (run 1 000 598).
#[test]
fn a_kept_element_a_whole_tree_left_out_shows_anew_later() {
    let start = State {
        seed: 3281310265418488883,
        tree: Rc::new(vec![T::Slot(0), T::Turn(0, vec![])]),
        inner: [false, true],
        order: vec![2, 4, 1, 0],
        second: false,
    };
    let (mut app, handles) = app_of(
        start.clone(),
        Mix {
            slots: true,
            windows: false,
            shared: false,
        },
    );
    let mut state = start;
    let batches = [
        vec![
            Edit::Tree(7368278900600867148, Rc::new(vec![T::Turn(0, vec![])])),
            Edit::Inner(0, true),
        ],
        vec![Edit::Tree(16247046330418632452, Rc::new(vec![T::Slot(0)]))],
    ];
    for (at, batch) in batches.iter().enumerate() {
        for edit in batch {
            edit.on(&handles, &mut state);
        }
        app.advance(Duration::ZERO);
        let kept = handles.keys.borrow()[2].expect("kept");
        assert_eq!(with(|dom| dom.live(kept)), at == 1, "after batch {at}");
    }
    handles.release();
}

/// A window opening in the middle of a batch settles only the ids its own tree holds: one a run
/// of the batch gave up before it opened, which a later run takes back or gives up again, keeps
/// its node in the first window till the flush (runs 1 291 and 1 000 867).
#[test]
fn a_window_opening_mid_batch_leaves_the_first_windows_ids_to_the_flush() {
    let cases = [
        (
            Mix {
                slots: false,
                windows: true,
                shared: false,
            },
            State {
                seed: 11990345903038681851,
                tree: Rc::new(vec![]),
                inner: [false, false],
                order: vec![0, 2],
                second: true,
            },
            vec![
                vec![Edit::Window(false)],
                vec![Edit::Tree(
                    10426024246199601106,
                    Rc::new(vec![T::Inner(1, vec![], vec![T::Leaf(Some(1), 3)])]),
                )],
                vec![
                    Edit::Inner(1, true),
                    Edit::Window(true),
                    Edit::Inner(1, false),
                ],
            ],
        ),
        (
            Mix {
                slots: true,
                windows: true,
                shared: true,
            },
            State {
                seed: 5289245271092475147,
                tree: Rc::new(vec![]),
                inner: [false, true],
                order: vec![2, 4, 1, 0, 3],
                second: true,
            },
            vec![
                vec![Edit::Window(false)],
                vec![Edit::Tree(
                    219104494273361714,
                    Rc::new(vec![T::Leaf(Some(0), 2)]),
                )],
                vec![Edit::Inner(0, true)],
                vec![
                    Edit::Tree(
                        13675275406935216479,
                        Rc::new(vec![T::Boxed(2, None, vec![T::Renamed(0, 6)])]),
                    ),
                    Edit::Window(true),
                    Edit::Tree(2335829957299555164, Rc::new(vec![])),
                ],
            ],
        ),
    ];
    for (mix, start, batches) in cases {
        let (mut app, handles) = app_of(start.clone(), mix);
        let mut state = start;
        for batch in &batches {
            for edit in batch {
                edit.on(&handles, &mut state);
            }
            commit(&mut app, batch);
        }
        let got = shown(&mut app, mix);
        handles.release();
        drop(app);
        let (mut fresh, handles) = app_of(state, mix);
        assert_eq!(shown(&mut fresh, mix), got);
        handles.release();
    }
}

/// Both with `TARVE_RANDOM_RUNS` runs each (1000 unless set), past the fixed ones; or the one run
/// `TARVE_RANDOM_RUN` names (one a failure names: from 1 000 000 on, with kept elements).
#[test]
#[ignore = "long: run with --ignored"]
fn many_random_batches() {
    if let Some(run) = std::env::var("TARVE_RANDOM_RUN")
        .ok()
        .and_then(|run| run.parse::<u64>().ok())
    {
        let failures = differential(run >= 1_000_000, run..run + 1, 25);
        assert!(failures.is_empty(), "{}", failures.join("\n"));
        return;
    }
    let runs: u64 = std::env::var("TARVE_RANDOM_RUNS")
        .ok()
        .and_then(|runs| runs.parse().ok())
        .unwrap_or(1000);
    let mut failures = differential(false, 1000..1000 + runs, 25);
    failures.extend(differential(true, 1_000_000..1_000_000 + runs, 25));
    println!(
        "{runs} runs of each mix, 25 batches each: {} failed",
        failures.len()
    );
    assert!(
        failures.is_empty(),
        "{} of {} runs failed:\n{}",
        failures.len(),
        2 * runs,
        failures.join("\n")
    );
}

thread_local! {
    static DROPS: RefCell<Vec<(&'static str, bool)>> = const { RefCell::new(Vec::new()) };
}

/// App data whose drop tells whether the arena was borrowed then.
struct Guard(&'static str);

impl Drop for Guard {
    fn drop(&mut self) {
        let busy = DOM.with(|dom| dom.try_borrow_mut().is_err());
        DROPS.with(|drops| drops.borrow_mut().push((self.0, busy)));
    }
}

fn drops() -> Vec<(&'static str, bool)> {
    DROPS.with(|drops| std::mem::take(&mut *drops.borrow_mut()))
}

/// The handlers of a subtree a region removes drop once, children first, outside the arena's
/// borrow.
#[test]
fn handlers_of_a_removed_subtree_drop_children_first_once_outside_the_arena() {
    drops();
    let on = Rc::new(Cell::new(None));
    let shared = on.clone();
    let mut app = Headless::new(
        move || {
            let now = signal(true);
            shared.set(Some(now));
            view! { <Column>{move || now.get().then(|| {
                let (outer, inner) = (Guard("outer"), Guard("inner"));
                view! { <div onClick={move |_| { let _held = &outer; }}><div onClick={move |_| { let _held = &inner; }}>"in"</div></div> }
            })}</Column> }
        },
        None,
    );
    on.get().unwrap().set(false);
    app.advance(Duration::ZERO);
    assert_eq!(drops(), vec![("inner", false), ("outer", false)]);
}

/// A removed keyed row's reactive attribute (its closure, the app's) drops once, outside the
/// arena's borrow.
#[test]
fn a_removed_rows_reactive_attribute_drops_outside_the_arena() {
    drops();
    let rows = Rc::new(Cell::new(None));
    let shared = rows.clone();
    let mut app = Headless::new(
        move || {
            let now = signal(vec![1u8, 2]);
            shared.set(Some(now));
            view! { <Column><For each={move || now.get()} key={|k: &u8| *k}>{|k: u8| {
                let guard = Guard(if k == 1 { "row1" } else { "row2" });
                view! { <Text id={move || { let _held = &guard; format!("row{k}") }}>"r"</Text> }
            }}</For></Column> }
        },
        None,
    );
    rows.get().unwrap().set(vec![2]);
    app.advance(Duration::ZERO);
    assert_eq!(drops(), vec![("row1", false)]);
}

/// A region's rerun taking an element over drops the last run's handler once, outside the arena's
/// borrow.
#[test]
fn a_taken_over_elements_old_handler_drops_once_outside_the_arena() {
    drops();
    let tick = Rc::new(Cell::new(None));
    let shared = tick.clone();
    let mut app = Headless::new(
        move || {
            let runs = signal(0u32);
            shared.set(Some(runs));
            view! { <Column>{move || {
                let run = runs.get();
                let guard = Guard(if run == 0 { "run0" } else { "later" });
                view! { <div onClick={move |_| { let _held = &guard; }}>{run}</div> }
            }}</Column> }
        },
        None,
    );
    tick.get().unwrap().set(1);
    app.advance(Duration::ZERO);
    assert_eq!(drops(), vec![("run0", false)]);
}

/// A box of `kind` around `kids`: a helper rendering data, as a tree view does.
fn part(kind: u8, kids: Vec<Node>) -> Node {
    match kind {
        0 => view! { <Column>{kids}</Column> }.into_node(),
        1 => view! { <Row>{kids}</Row> }.into_node(),
        _ => view! { <div>{kids}</div> }.into_node(),
    }
}

/// `Row > div > Text` becomes `div`: the div takes the old div's node out of the removed Row, and
/// its old text goes with a remove of its own.
#[test]
fn a_box_taken_out_of_its_removed_parent_drops_its_old_child() {
    let wide = Rc::new(Cell::new(None));
    let shared = wide.clone();
    let mut app = Headless::new(
        move || {
            let now = signal(true);
            shared.set(Some(now));
            view! { <Column>{move || {
                let kids = if now.get() { vec![part(1, vec![part(2, vec![view! { <Text>"x"</Text> }.into_node()])])] } else { vec![part(2, Vec::new())] };
                view! { <Column>{kids}</Column> }
            }}</Column> }
        },
        None,
    );
    wide.get().unwrap().set(false);
    app.advance(Duration::ZERO);
    assert!(
        !app.document().to_string().contains("\"x\""),
        "the text went"
    );
}

/// An element whose bound id changes and that a rerun then leaves out, in one batch: its parent
/// lists its children again without it.
#[test]
fn an_element_renamed_then_left_out_in_one_batch_goes() {
    let handles = Rc::new(Cell::new(None));
    let shared = handles.clone();
    let mut app = Headless::new(
        move || {
            let (named, shown) = (signal(true), signal(true));
            shared.set(Some((named, shown)));
            view! { <Column>{move || {
                let kids: Vec<Node> = if shown.get() {
                    vec![view! { <Text id={move || if named.get() { "a".to_string() } else { "b".to_string() }}>"r"</Text> }.into_node()]
                } else {
                    Vec::new()
                };
                view! { <Row>{kids}</Row> }
            }}</Column> }
        },
        None,
    );
    let (named, shown) = handles.get().unwrap();
    named.set(false);
    shown.set(false);
    app.advance(Duration::ZERO);
    assert!(
        !app.document().to_string().contains("\"r\""),
        "the text went"
    );
}

/// Two elements swap their bound ids while a rerun leaves the first out (`wrapped`: with the box
/// around it), in one batch: the second takes the first's old node, whose child goes once.
fn swapped_and_left_out(wrapped: bool) {
    let handles = Rc::new(Cell::new(None));
    let shared = handles.clone();
    let mut app = Headless::new(
        move || {
            let (swap, shown) = (signal(false), signal(true));
            shared.set(Some((swap, shown)));
            view! { <Column>
                {move || {
                    let kids: Vec<Node> = if shown.get() {
                        let named = view! { <Row id={move || if swap.get() { "b" } else { "a" }.to_string()}><Text>"1"</Text></Row> }.into_node();
                        vec![if wrapped { view! { <Column>{named}</Column> }.into_node() } else { named }]
                    } else {
                        Vec::new()
                    };
                    view! { <Row>{kids}</Row> }
                }}
                <Row id={move || if swap.get() { "a" } else { "b" }.to_string()}><Text>"2"</Text></Row>
            </Column> }
        },
        None,
    );
    let (swap, shown) = handles.get().unwrap();
    swap.set(true);
    shown.set(false);
    app.advance(Duration::ZERO);
    let document = app.document().to_string();
    assert!(
        !document.contains("\"1\"") && document.contains("\"2\""),
        "{document}"
    );
}

#[test]
fn an_element_whose_id_another_takes_left_out_in_one_batch() {
    swapped_and_left_out(false);
}

#[test]
fn an_element_whose_id_another_takes_left_out_with_its_box_in_one_batch() {
    swapped_and_left_out(true);
}

/// A kept element leaves its slot, which a rerun then removes, in one batch; it goes into a kept
/// box that is on no screen (`into_box`), or nowhere.
fn leaving_a_slot_that_goes(into_box: bool) {
    let handles = Rc::new(RefCell::new(None));
    let shared = handles.clone();
    let mut app = Headless::new(
        move || {
            let (placed, gone) = (signal(false), signal(false));
            let m2 = kept(view! { <Text id="m2">"m2"</Text> }.into_node());
            let k2 = m2.keys()[0];
            let nested = crate::components::tabs::shown(move || {
                if into_box && placed.get() {
                    vec![k2]
                } else {
                    Vec::new()
                }
            });
            let holder = kept(view! { <Column id="m0">{nested}</Column> }.into_node());
            *shared.borrow_mut() = Some((placed, gone, vec![k2, holder.keys()[0]]));
            let held = Rc::new((m2, holder));
            view! { <Column>{move || {
                let _held = &held;
                let kids: Vec<Node> = if gone.get() {
                    Vec::new()
                } else {
                    vec![crate::components::tabs::shown(move || if placed.get() { Vec::new() } else { vec![k2] })]
                };
                view! { <Column>{kids}</Column> }
            }}</Column> }
        },
        None,
    );
    let (placed, gone, keys) = handles.borrow_mut().take().unwrap();
    placed.set(true);
    gone.set(true);
    let result = catch_unwind(AssertUnwindSafe(|| {
        app.advance(Duration::ZERO);
        app.document().to_string().contains("\"m2\"")
    }));
    with(|dom| keys.iter().for_each(|key| dom.release(*key)));
    drop(app);
    match result {
        Ok(shows) => assert!(!shows, "m2 shows, though nothing on screen holds it"),
        Err(error) => std::panic::resume_unwind(error),
    }
}

#[test]
fn a_kept_element_moving_into_a_kept_box_off_screen_as_its_slot_goes() {
    leaving_a_slot_that_goes(true);
}

#[test]
fn a_kept_element_leaving_its_slot_as_the_slot_goes() {
    leaving_a_slot_that_goes(false);
}

/// A kept box on screen leaves it (its slot shows it no more, then a rerun removes the slot) while
/// a kept element goes into the box, in one batch: what the batch made under the box goes with it,
/// and the element shows nowhere.
#[test]
fn a_kept_element_going_into_a_kept_box_that_leaves_the_screen() {
    let handles = Rc::new(RefCell::new(None));
    let shared = handles.clone();
    let mut app = Headless::new(
        move || {
            let (placed, gone) = (signal(false), signal(false));
            let m2 = kept(view! { <Text id="m2">"m2"</Text> }.into_node());
            let k2 = m2.keys()[0];
            let nested =
                crate::components::tabs::shown(
                    move || if placed.get() { vec![k2] } else { Vec::new() },
                );
            let holder = kept(view! { <Column id="m0">{nested}</Column> }.into_node());
            let k0 = holder.keys()[0];
            *shared.borrow_mut() = Some((placed, gone, vec![k2, k0]));
            let held = Rc::new((m2, holder));
            view! { <Column>{move || {
                let _held = &held;
                let kids: Vec<Node> = if gone.get() {
                    Vec::new()
                } else {
                    vec![crate::components::tabs::shown(move || if placed.get() { Vec::new() } else { vec![k0] })]
                };
                view! { <Column>{kids}</Column> }
            }}</Column> }
        },
        None,
    );
    let (placed, gone, keys) = handles.borrow_mut().take().unwrap();
    placed.set(true);
    gone.set(true);
    let result = catch_unwind(AssertUnwindSafe(|| {
        app.advance(Duration::ZERO);
        app.document().to_string().contains("\"m2\"")
    }));
    with(|dom| keys.iter().for_each(|key| dom.release(*key)));
    drop(app);
    match result {
        Ok(shows) => assert!(!shows, "m2 shows, though its box left the screen"),
        Err(error) => std::panic::resume_unwind(error),
    }
}
