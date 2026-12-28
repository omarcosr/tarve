//! Hot reload of a dev build (the `hot` feature, which `tarve dev` builds with): `view!` reads its
//! literals through slots of its view and marks the nodes it writes with their places in its
//! template (tarve-macros src/hot.rs). `tarve dev` (packages/core/rust-hot.ts) sends what a saved
//! edit changes through the pipe `TARVE_DEV_HOT` names; the app applies it on its own thread, then
//! the normal flush sends it to the window. A slot's new value reaches what reads it (a prop whose
//! setter takes a reactive `Prop`, a text, a class, a style); a new structure moves the view's
//! nodes, keeping what they hold (signals, handlers), and builds new HTML elements and texts.
//! Anything else answers `rebuild`, and `tarve dev` rebuilds and restarts the app, which then
//! opens where the last one was (`TARVE_DEV_STATE`).

use crate::dom::{self, Key, Node};
use crate::props::{IntoProp, Prop};
use crate::reactive::{Owner, Signal, effect};
use crate::style::{ClassProp, StyleProp};
use crate::view::View as Viewable;
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::Value;
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A `view!` call, as `file!()`, `line!()` and `column!()` name it: what `tarve dev` sends to.
pub struct View {
    file: &'static str,
    line: u32,
    column: u32,
}

impl View {
    pub const fn new(file: &'static str, line: u32, column: u32) -> Self {
        Self { file, line, column }
    }
}

/// How a slot's literal is read: through a value that follows it, or once.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Unknown,
    Live,
    Plain,
}

struct SlotState {
    /// The last edit's value; `None` as built.
    value: Option<Value>,
    /// The value as built, once read.
    built: Option<Value>,
    version: Option<Signal<u64>>,
    mode: Mode,
    /// The prop a plain read went to, for the message.
    name: &'static str,
    /// The text a `&'static str` read gave, kept for the value it came from.
    text: Option<(String, &'static str)>,
    style: Option<tarve_style::Style>,
}

impl Default for SlotState {
    fn default() -> Self {
        Self {
            value: None,
            built: None,
            version: None,
            mode: Mode::Unknown,
            name: "",
            text: None,
            style: None,
        }
    }
}

struct ViewState {
    view: &'static View,
    slots: Vec<SlotState>,
    /// The structure each root has now, where it is not the built one.
    plans: FxHashMap<u32, Rc<Plan>>,
}

/// What one run of a root built.
struct Inst {
    generation: u32,
    view: &'static View,
    root: u32,
    owner: Option<Owner>,
    /// Each built template node's nodes, as marked.
    keys: Vec<Option<Vec<Key>>>,
    closed: bool,
    /// Where a structure was applied: each moved parent's children, the top's, what it built.
    runs: FxHashMap<usize, Vec<Key>>,
    top: Option<Vec<Key>>,
    extras: Vec<Key>,
}

#[derive(Default)]
struct State {
    views: FxHashMap<usize, ViewState>,
    instances: Vec<Option<Inst>>,
    free: Vec<u32>,
    generation: u32,
    /// Edits of views that have not run yet, by where they are.
    pending: Vec<(String, u32, u32, Rc<Update>)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|state| f(&mut state.borrow_mut()))
}

fn view_id(view: &'static View) -> usize {
    std::ptr::from_ref(view) as usize
}

/// The file `tarve dev` names (absolute) is the one `file!()` names (as rustc was given it).
fn same_file(absolute: &str, given: &str) -> bool {
    let normal = |path: &str| path.replace('\\', "/");
    let (absolute, given) = (normal(absolute), normal(given));
    absolute == given || absolute.ends_with(&format!("/{given}"))
}

impl State {
    fn view(&mut self, view: &'static View) -> &mut ViewState {
        let id = view_id(view);
        if let std::collections::hash_map::Entry::Vacant(entry) = self.views.entry(id) {
            let state = entry.insert(ViewState {
                view,
                slots: Vec::new(),
                plans: FxHashMap::default(),
            });
            for (file, line, column, update) in &self.pending {
                if *line == view.line && *column == view.column && same_file(file, view.file) {
                    update.store(state);
                }
            }
        }
        self.views.get_mut(&id).expect("inserted above")
    }

    fn inst(&mut self, h: Instance) -> Option<&mut Inst> {
        self.instances
            .get_mut(h.index as usize)?
            .as_mut()
            .filter(|inst| inst.generation == h.generation)
    }
}

fn with_slot<R>(view: &'static View, n: u32, f: impl FnOnce(&mut SlotState) -> R) -> R {
    with_state(|state| {
        let slots = &mut state.view(view).slots;
        let n = n as usize;
        if slots.len() <= n {
            slots.resize_with(n + 1, SlotState::default);
        }
        f(&mut slots[n])
    })
}

/// The signal a read of slot `n` follows.
fn version(view: &'static View, n: u32) -> Signal<u64> {
    let current = with_slot(view, n, |slot| slot.version);
    if let Some(signal) = current.filter(Signal::is_alive) {
        return signal;
    }
    let signal = crate::reactive::unowned(|| Signal::new(0));
    with_slot(view, n, |slot| slot.version = Some(signal));
    signal
}

/// A literal type: what a slot's value is read as.
pub trait Lit: Copy + 'static {
    fn to_value(self) -> Value;
    fn from_value(value: &Value, text: &mut Option<(String, &'static str)>) -> Option<Self>;
}

macro_rules! int_lit {
    ($($ty:ty)*) => {$(
        impl Lit for $ty {
            fn to_value(self) -> Value {
                serde_json::Number::from_i128(self as i128).map_or(Value::Null, Value::Number)
            }
            fn from_value(value: &Value, _: &mut Option<(String, &'static str)>) -> Option<Self> {
                let n = value.as_number()?;
                n.as_i128().or_else(|| n.as_u128().and_then(|n| i128::try_from(n).ok())).and_then(|n| <$ty>::try_from(n).ok())
            }
        }
    )*};
}

int_lit!(i8 i16 i32 i64 i128 isize u8 u16 u32 u64 usize);

impl Lit for u128 {
    fn to_value(self) -> Value {
        serde_json::Number::from_u128(self).map_or(Value::Null, Value::Number)
    }
    fn from_value(value: &Value, _: &mut Option<(String, &'static str)>) -> Option<Self> {
        value.as_number()?.as_u128()
    }
}

macro_rules! float_lit {
    ($($ty:ty)*) => {$(
        impl Lit for $ty {
            fn to_value(self) -> Value {
                serde_json::Number::from_f64(self as f64).map_or(Value::Null, Value::Number)
            }
            #[allow(clippy::cast_possible_truncation)]
            fn from_value(value: &Value, _: &mut Option<(String, &'static str)>) -> Option<Self> {
                value.as_f64().map(|n| n as $ty)
            }
        }
    )*};
}

float_lit!(f32 f64);

impl Lit for bool {
    fn to_value(self) -> Value {
        Value::Bool(self)
    }
    fn from_value(value: &Value, _: &mut Option<(String, &'static str)>) -> Option<Self> {
        value.as_bool()
    }
}

impl Lit for char {
    fn to_value(self) -> Value {
        Value::String(self.to_string())
    }
    fn from_value(value: &Value, _: &mut Option<(String, &'static str)>) -> Option<Self> {
        let mut chars = value.as_str()?.chars();
        chars.next().filter(|_| chars.next().is_none())
    }
}

impl Lit for &'static str {
    fn to_value(self) -> Value {
        Value::String(self.to_owned())
    }
    /// A dev build's edits leak their texts: each value once per slot.
    fn from_value(value: &Value, text: &mut Option<(String, &'static str)>) -> Option<Self> {
        let value = value.as_str()?;
        if let Some((kept, leaked)) = text
            && kept == value
        {
            return Some(*leaked);
        }
        let leaked: &'static str = Box::leak(value.to_owned().into_boxed_str());
        *text = Some((value.to_owned(), leaked));
        Some(leaked)
    }
}

fn value_of<L: Lit>(view: &'static View, n: u32, lit: L) -> L {
    with_slot(view, n, |slot| {
        if slot.built.is_none() {
            slot.built = Some(lit.to_value());
        }
        let value = slot.value.clone();
        value
            .and_then(|value| L::from_value(&value, &mut slot.text))
            .unwrap_or(lit)
    })
}

/// Slot `n`'s value, a dependency of what runs.
pub fn read<L: Lit>(view: &'static View, n: u32, lit: L) -> L {
    version(view, n).get();
    value_of(view, n, lit)
}

/// Slot `n`'s value now, for a setter that takes no reactive value.
pub fn current<L: Lit>(view: &'static View, n: u32, lit: L) -> L {
    value_of(view, n, lit)
}

fn set_mode(view: &'static View, n: u32, mode: Mode, name: &'static str) {
    with_slot(view, n, |slot| {
        if slot.mode != Mode::Plain {
            slot.mode = mode;
            slot.name = name;
        }
    });
}

/// The prop or field named `K` of a built-in tag (`key("size")`) takes `Target` (`props!`).
pub trait HotTarget<const K: u64> {
    type Target;
}

/// A reactive prop's type.
pub trait IsProp {}
impl<T> IsProp for Prop<T> {}
impl<T> IsProp for Option<Prop<T>> {}

/// A builder, before a literal's setter: which way it takes the literal is found by its type
/// (`(&&&probe(b)).form()`: `ViaTarget`, then `ViaMember`, then `ViaPlain`).
pub struct Probed<B, const K: u64>(Cell<Option<B>>);

pub fn probe<const K: u64, B>(builder: B) -> Probed<B, K> {
    Probed(Cell::new(Some(builder)))
}

impl<B, const K: u64> Probed<B, K> {
    fn take(&self) -> B {
        self.0.take().expect("a probe is read once")
    }
}

/// The setter takes a reactive `Prop`: it gets one that follows the slot.
pub struct Live<B>(B);

/// The setter takes no reactive value: it gets the slot's value now.
pub struct Plain<B>(B);

impl<B> Live<B> {
    pub fn set<L: Lit, R>(
        self,
        view: &'static View,
        n: u32,
        name: &'static str,
        lit: L,
        setter: impl FnOnce(B, HotRead<L>) -> R,
    ) -> R {
        set_mode(view, n, Mode::Live, name);
        setter(self.0, HotRead { view, n, lit })
    }
}

impl<B> Plain<B> {
    pub fn set<L: Lit, R>(
        self,
        view: &'static View,
        n: u32,
        name: &'static str,
        lit: L,
        setter: impl FnOnce(B, L) -> R,
    ) -> R {
        set_mode(view, n, Mode::Plain, name);
        setter(self.0, current(view, n, lit))
    }
}

pub trait ViaTarget<B> {
    fn form(&self) -> Live<B>;
}

impl<B, const K: u64> ViaTarget<B> for &&Probed<B, K>
where
    B: HotTarget<K>,
    <B as HotTarget<K>>::Target: IsProp,
{
    fn form(&self) -> Live<B> {
        Live(self.take())
    }
}

pub trait ViaMember<B> {
    fn form(&self) -> Live<B>;
}

impl<B, const K: u64> ViaMember<B> for &Probed<B, K>
where
    B: crate::object::Member<K>,
    <B as crate::object::Member<K>>::Value: IsProp,
{
    fn form(&self) -> Live<B> {
        Live(self.take())
    }
}

pub trait ViaPlain<B> {
    fn form(&self) -> Plain<B>;
}

impl<B, const K: u64> ViaPlain<B> for Probed<B, K> {
    fn form(&self) -> Plain<B> {
        Plain(self.take())
    }
}

/// A literal given to a setter that takes a reactive `Prop`: a prop following its slot, converted
/// as the literal itself would be.
pub struct HotRead<L> {
    view: &'static View,
    n: u32,
    lit: L,
}

fn fixed<T>(prop: Prop<T>) -> T {
    match prop {
        Prop::Static(value) => value,
        Prop::Dynamic(read) => read(),
    }
}

impl<L: Lit> HotRead<L> {
    fn prop<T: 'static>(self) -> Prop<T>
    where
        L: IntoProp<Prop<T>>,
    {
        let HotRead { view, n, lit } = self;
        Prop::Dynamic(Rc::new(move || fixed(read(view, n, lit).into_prop())))
    }
}

impl<L: Lit + IntoProp<Prop<T>>, T: 'static> IntoProp<Prop<T>> for HotRead<L> {
    fn into_prop(self) -> Prop<T> {
        self.prop()
    }
}

impl<L: Lit + IntoProp<Prop<T>>, T: 'static> IntoProp<Option<Prop<T>>> for HotRead<L> {
    fn into_prop(self) -> Option<Prop<T>> {
        Some(self.prop())
    }
}

impl<L: Lit + IntoProp<Prop<T>>, T: 'static> From<HotRead<L>> for Prop<T> {
    fn from(read: HotRead<L>) -> Self {
        read.prop()
    }
}

/// A literal text child: a text node following slot `n`.
pub fn text(view: &'static View, h: Instance, index: u32, n: u32, built: &'static str) -> Node {
    mark(h, index, text_node(view, n, built))
}

fn text_node(view: &'static View, n: u32, built: &'static str) -> Node {
    let node = dom::text_node(Cow::Borrowed(built));
    let key = node.keys()[0];
    effect(move || {
        let text = read_text(view, n, built);
        dom::with(|dom| dom.set_text(key, text));
    });
    node
}

fn read_text(view: &'static View, n: u32, built: &'static str) -> Cow<'static, str> {
    version(view, n).get();
    with_slot(view, n, |slot| {
        match slot.value.as_ref().and_then(Value::as_str) {
            Some(text) => Cow::Owned(text.to_owned()),
            None => Cow::Borrowed(built),
        }
    })
}

/// A literal class (`class="p-4"`), following slot `n`.
pub struct Class {
    view: &'static View,
    n: u32,
    built: &'static str,
}

pub fn class(view: &'static View, n: u32, built: &'static str) -> Class {
    Class { view, n, built }
}

impl Class {
    fn read(self) -> Rc<dyn Fn() -> String> {
        let Class { view, n, built } = self;
        Rc::new(move || read_text(view, n, built).into_owned())
    }
}

impl IntoProp<ClassProp> for Class {
    fn into_prop(self) -> ClassProp {
        ClassProp::Text(Prop::Dynamic(self.read()))
    }
}

impl IntoProp<Prop<String>> for Class {
    fn into_prop(self) -> Prop<String> {
        Prop::Dynamic(self.read())
    }
}

impl IntoProp<String> for Class {
    fn into_prop(self) -> String {
        set_mode(self.view, self.n, Mode::Plain, "class");
        read_text(self.view, self.n, self.built).into_owned()
    }
}

/// A literal style (`style="padding: 2px"`, `style={{ padding: 2 }}`), following slot `n`.
pub struct HotStyle<F> {
    view: &'static View,
    n: u32,
    built: F,
}

pub fn style<F: Fn() -> tarve_style::Style + 'static>(
    view: &'static View,
    n: u32,
    built: F,
) -> HotStyle<F> {
    HotStyle { view, n, built }
}

fn read_style(
    view: &'static View,
    n: u32,
    built: &dyn Fn() -> tarve_style::Style,
) -> tarve_style::Style {
    version(view, n).get();
    let style = with_slot(view, n, |slot| {
        if slot.style.is_none()
            && let Some(value) = &slot.value
        {
            slot.style = tarve_style::Style::from_json(value).ok();
        }
        slot.style.clone()
    });
    style.unwrap_or_else(built)
}

impl<F: Fn() -> tarve_style::Style + 'static> HotStyle<F> {
    fn read(self) -> Rc<dyn Fn() -> tarve_style::Style> {
        let HotStyle { view, n, built } = self;
        Rc::new(move || read_style(view, n, &built))
    }

    fn once(self) -> tarve_style::Style {
        set_mode(self.view, self.n, Mode::Plain, "style");
        read_style(self.view, self.n, &self.built)
    }
}

impl<F: Fn() -> tarve_style::Style + 'static> IntoProp<StyleProp> for HotStyle<F> {
    fn into_prop(self) -> StyleProp {
        StyleProp::Dynamic(self.read())
    }
}

impl<F: Fn() -> tarve_style::Style + 'static> IntoProp<Prop<tarve_style::Style>> for HotStyle<F> {
    fn into_prop(self) -> Prop<tarve_style::Style> {
        Prop::Dynamic(self.read())
    }
}

impl<F: Fn() -> tarve_style::Style + 'static> IntoProp<Option<Prop<tarve_style::Style>>>
    for HotStyle<F>
{
    fn into_prop(self) -> Option<Prop<tarve_style::Style>> {
        Some(Prop::Dynamic(self.read()))
    }
}

impl<F: Fn() -> tarve_style::Style + 'static> IntoProp<tarve_style::Style> for HotStyle<F> {
    fn into_prop(self) -> tarve_style::Style {
        self.once()
    }
}

impl<F: Fn() -> tarve_style::Style + 'static> IntoProp<Option<tarve_style::Style>> for HotStyle<F> {
    fn into_prop(self) -> Option<tarve_style::Style> {
        Some(self.once())
    }
}

/// One run of a root of a view: what its marks go to.
#[derive(Clone, Copy, Debug)]
pub struct Instance {
    index: u32,
    generation: u32,
}

/// A run of root `root` of `view` starts.
pub fn open(view: &'static View, root: u32) -> Instance {
    let owner = Owner::current();
    let h = with_state(|state| {
        state.view(view);
        state.generation = state.generation.wrapping_add(1);
        let generation = state.generation;
        let inst = Inst {
            generation,
            view,
            root,
            owner,
            keys: Vec::new(),
            closed: false,
            runs: FxHashMap::default(),
            top: None,
            extras: Vec::new(),
        };
        let index = match state.free.pop() {
            Some(index) => {
                state.instances[index as usize] = Some(inst);
                index
            }
            None => {
                state.instances.push(Some(inst));
                u32::try_from(state.instances.len() - 1).expect("instances fit in u32")
            }
        };
        Instance { index, generation }
    });
    if owner.is_some() {
        crate::reactive::on_cleanup(move || {
            with_state(|state| {
                if state.inst(h).is_some() {
                    state.instances[h.index as usize] = None;
                    state.free.push(h.index);
                }
            });
        });
    }
    h
}

/// Template node `index` of the run is `node`.
pub fn mark(h: Instance, index: u32, node: Node) -> Node {
    let keys = node.keys().to_vec();
    with_state(|state| {
        if let Some(inst) = state.inst(h) {
            let index = index as usize;
            if inst.keys.len() <= index {
                inst.keys.resize(index + 1, None);
            }
            inst.keys[index] = Some(keys);
        }
    });
    node
}

/// The run built `body`: where its root has another structure now, it gets that one.
pub fn close(h: Instance, body: impl Viewable) -> Node {
    let node = body.into_node();
    let plan = with_state(|state| {
        let inst = state.inst(h)?;
        inst.closed = true;
        let (view, root) = (inst.view, inst.root);
        state.view(view).plans.get(&root).cloned()
    });
    let Some(plan) = plan else {
        return node;
    };
    let top = node.into_keys();
    match prepare(h, &plan, Some(&top)).map(|prepared| commit(prepared, Some(top.clone()))) {
        Ok(keys) => Node::from_keys(keys.unwrap_or(top)),
        Err(error) => {
            notify(&format!(
                "{{\"rebuild\":{}}}",
                serde_json::Value::String(error)
            ));
            Node::from_keys(top)
        }
    }
}

/// A structure for one root: its nodes, each a built one (`from`) or a new HTML element or text.
struct Plan {
    root: u32,
    b_children: Vec<Vec<usize>>,
    b_top: Vec<usize>,
    b_intrinsic: Vec<bool>,
    nodes: Vec<PNode>,
    top: Vec<usize>,
    removed: Vec<usize>,
}

enum PNode {
    From {
        b: usize,
        children: Option<Vec<usize>>,
    },
    Element {
        tag: String,
        attrs: Vec<(String, u32)>,
        children: Vec<usize>,
    },
    Text {
        slot: u32,
    },
}

impl Plan {
    fn parse(value: &Value) -> Result<Plan, String> {
        let list = |value: &Value| -> Vec<usize> {
            value
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_u64)
                        .map(|n| n as usize)
                        .collect()
                })
                .unwrap_or_default()
        };
        let b = &value["b"];
        let nodes = value["nodes"]
            .as_array()
            .ok_or("a plan without nodes")?
            .iter()
            .map(|node| {
                if let Some(b) = node["from"].as_u64() {
                    PNode::From {
                        b: b as usize,
                        children: node.get("children").map(list),
                    }
                } else if let Some(tag) = node["element"].as_str() {
                    let attrs = node["attrs"]
                        .as_array()
                        .map(|attrs| {
                            attrs
                                .iter()
                                .filter_map(|a| {
                                    Some((
                                        a[0].as_str()?.to_owned(),
                                        u32::try_from(a[1].as_u64()?).ok()?,
                                    ))
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    PNode::Element {
                        tag: tag.to_owned(),
                        attrs,
                        children: list(&node["children"]),
                    }
                } else {
                    PNode::Text {
                        slot: node["text"]
                            .as_u64()
                            .and_then(|n| u32::try_from(n).ok())
                            .unwrap_or(0),
                    }
                }
            })
            .collect();
        Ok(Plan {
            root: value["root"]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or("a plan without its root")?,
            b_children: b["children"]
                .as_array()
                .map(|all| all.iter().map(list).collect())
                .unwrap_or_default(),
            b_top: list(&b["top"]),
            b_intrinsic: b["intrinsic"]
                .as_array()
                .map(|all| all.iter().map(|v| v.as_bool() == Some(true)).collect())
                .unwrap_or_default(),
            nodes,
            top: list(&value["top"]),
            removed: list(&value["removed"]),
        })
    }

    /// The built structure, for a root edited back to it.
    fn built(&self) -> Plan {
        let nodes = (0..self.b_children.len())
            .map(|b| PNode::From {
                b,
                children: (self.b_intrinsic[b] || !self.b_children[b].is_empty())
                    .then(|| self.b_children[b].clone()),
            })
            .collect();
        Plan {
            root: self.root,
            b_children: self.b_children.clone(),
            b_top: self.b_top.clone(),
            b_intrinsic: self.b_intrinsic.clone(),
            nodes,
            top: self.b_top.clone(),
            removed: Vec::new(),
        }
    }

    fn is_built(&self) -> bool {
        self.removed.is_empty()
            && self.top == self.b_top
            && self.nodes.iter().enumerate().all(|(s, node)| match node {
                PNode::From { b, children } => {
                    *b == s && children.as_ref().is_none_or(|c| *c == self.b_children[*b])
                }
                _ => false,
            })
    }
}

/// An edit of one view: its slots' values (the built ones', then the new nodes' after them) and
/// its roots' structures.
struct Update {
    slots: Vec<(u32, Value)>,
    plans: Vec<Rc<Plan>>,
}

impl Update {
    fn parse(value: &Value) -> Result<Update, String> {
        let pairs = |key: &str| -> Vec<(u32, Value)> {
            value[key]
                .as_array()
                .map(|pairs| {
                    pairs
                        .iter()
                        .filter_map(|pair| {
                            Some((u32::try_from(pair[0].as_u64()?).ok()?, pair[1].clone()))
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut slots = pairs("slots");
        slots.extend(pairs("extra"));
        let plans = value["roots"]
            .as_array()
            .map(|roots| roots.iter().map(Plan::parse).collect::<Result<Vec<_>, _>>())
            .transpose()?;
        Ok(Update {
            slots,
            plans: plans.unwrap_or_default().into_iter().map(Rc::new).collect(),
        })
    }

    fn values(&self) -> impl Iterator<Item = (u32, &Value)> {
        self.slots.iter().map(|(n, value)| (*n, value))
    }

    /// Writes its values and structures into a view that has not run yet.
    fn store(&self, state: &mut ViewState) {
        for (n, value) in self.values() {
            let n = n as usize;
            if state.slots.len() <= n {
                state.slots.resize_with(n + 1, SlotState::default);
            }
            state.slots[n].value = Some(value.clone());
            state.slots[n].style = None;
        }
        for plan in &self.plans {
            state.plans.insert(plan.root, plan.clone());
        }
    }
}

/// What a structure does to one run, found before anything changes.
struct Prepared {
    h: Instance,
    plan: Rc<Plan>,
    view: &'static View,
    owner: Option<Owner>,
    keys: Vec<Option<Vec<Key>>>,
    /// Each parent whose children change: the plan's node, the built node, where its children
    /// are and the ones it holds now there.
    parents: Vec<(usize, usize, Key, Vec<Key>)>,
    /// The top's nodes now and where they are (`None`: not placed yet).
    top: Option<(Option<Key>, Vec<Key>)>,
    extras: Vec<Key>,
}

fn prepare(h: Instance, plan: &Rc<Plan>, detached_top: Option<&[Key]>) -> Result<Prepared, String> {
    let (view, owner, keys, runs, top_now, extras) = with_state(|state| {
        let inst = state.inst(h)?;
        Some((
            inst.view,
            inst.owner,
            inst.keys.clone(),
            inst.runs.clone(),
            inst.top.clone(),
            inst.extras.clone(),
        ))
    })
    .ok_or("the view's run is gone")?;
    if owner.is_some_and(|owner| !owner.is_alive()) {
        return Err("the view's owner is gone".into());
    }
    let keys_of = |b: usize| -> Result<Vec<Key>, String> {
        keys.get(b).cloned().flatten().ok_or_else(|| {
            "a node of the view was never built (a closure child, or a part not shown yet)"
                .to_owned()
        })
    };
    let built_run = |children: &[usize]| -> Result<Vec<Key>, String> {
        let mut run = Vec::new();
        for &c in children {
            run.extend(keys_of(c)?);
        }
        Ok(run)
    };
    for node in &plan.nodes {
        match node {
            PNode::From { b, .. } => {
                keys_of(*b)?;
            }
            PNode::Element { tag, .. } if !CREATABLE.contains(&tag.as_str()) => {
                return Err(format!(
                    "an added <{tag}> is no HTML element the app can build without a rebuild"
                ));
            }
            _ => {}
        }
    }
    let from = |s: usize| match plan.nodes[s] {
        PNode::From { b, .. } => Some(b),
        _ => None,
    };
    let mut parents = Vec::new();
    for (s, node) in plan.nodes.iter().enumerate() {
        let PNode::From {
            b,
            children: Some(children),
        } = node
        else {
            continue;
        };
        let mapped: Vec<Option<usize>> = children.iter().map(|&c| from(c)).collect();
        let built: Vec<Option<usize>> = plan.b_children[*b].iter().map(|&c| Some(c)).collect();
        if mapped == built && !runs.contains_key(b) {
            continue;
        }
        let run = match runs.get(b) {
            Some(run) => run.clone(),
            None => built_run(&plan.b_children[*b])?,
        };
        let container = if plan.b_intrinsic[*b] {
            keys_of(*b)?[0]
        } else {
            let first = run
                .first()
                .ok_or("the children of a component that had none moved")?;
            dom::with(|dom| dom.get(*first).and_then(|el| el.parent))
                .ok_or("a component's children are not placed")?
        };
        check_run(container, &run)?;
        parents.push((s, *b, container, run));
    }
    let top_mapped: Vec<Option<usize>> = plan.top.iter().map(|&s| from(s)).collect();
    let top_built: Vec<Option<usize>> = plan.b_top.iter().map(|&b| Some(b)).collect();
    let top = match detached_top {
        Some(top) => (top_mapped != top_built).then(|| (None, top.to_vec())),
        None if top_mapped == top_built && top_now.is_none() => None,
        None => {
            let run = match top_now {
                Some(run) => run,
                None => built_run(&plan.b_top)?,
            };
            let first = run.first().ok_or("the view's top is empty")?;
            let container = dom::with(|dom| dom.get(*first).and_then(|el| el.parent))
                .ok_or("the view is not placed")?;
            check_run(container, &run)?;
            Some((Some(container), run))
        }
    };
    Ok(Prepared {
        h,
        plan: plan.clone(),
        view,
        owner,
        keys,
        parents,
        top,
        extras,
    })
}

/// `run` stands in order, in one piece, among `container`'s children.
fn check_run(container: Key, run: &[Key]) -> Result<(), String> {
    dom::with(|dom| {
        let children = &dom
            .get(container)
            .ok_or("a parent of the view is gone")?
            .children;
        if run.is_empty() {
            return Ok(());
        }
        let start = children
            .iter()
            .position(|k| *k == run[0])
            .ok_or("the view's nodes moved")?;
        if children.get(start..start + run.len()) == Some(run) {
            Ok(())
        } else {
            Err("the view's nodes moved".into())
        }
    })
}

/// `children` with `old` (in one piece, or nothing: at the end) replaced by `new`.
fn splice(children: &[Key], old: &[Key], new: &[Key]) -> Vec<Key> {
    let start = old
        .first()
        .and_then(|first| children.iter().position(|k| k == first))
        .unwrap_or(children.len());
    let mut out = children[..start].to_vec();
    out.extend_from_slice(new);
    out.extend_from_slice(&children[(start + old.len()).min(children.len())..]);
    out
}

/// Applies a prepared structure; the top's new nodes when it was not placed yet.
fn commit(prepared: Prepared, detached: Option<Vec<Key>>) -> Option<Vec<Key>> {
    let Prepared {
        h,
        plan,
        view,
        owner,
        keys,
        parents,
        top,
        extras,
    } = prepared;
    let build = |f: &dyn Fn() -> Node| -> Node {
        match owner {
            Some(owner) => owner.run(f),
            None => f(),
        }
    };
    let mut s_keys: Vec<Vec<Key>> = Vec::with_capacity(plan.nodes.len());
    let mut created = Vec::new();
    for node in &plan.nodes {
        let made = match node {
            PNode::From { b, .. } => keys[*b].clone().unwrap_or_default(),
            PNode::Element { tag, attrs, .. } => {
                let node = build(&|| create(view, tag, attrs).unwrap_or_default());
                node.into_keys()
            }
            PNode::Text { slot } => {
                let slot = *slot;
                build(&|| text_node(view, slot, "")).into_keys()
            }
        };
        if !matches!(node, PNode::From { .. }) {
            created.extend(made.iter().copied());
        }
        s_keys.push(made);
    }
    let run_of = |children: &[usize]| -> Vec<Key> {
        children
            .iter()
            .flat_map(|&c| s_keys[c].iter().copied())
            .collect()
    };
    let mut runs = Vec::new();
    for (s, b, container, old) in &parents {
        let PNode::From {
            children: Some(children),
            ..
        } = &plan.nodes[*s]
        else {
            continue;
        };
        let new = run_of(children);
        dom::with(|dom| {
            let current = dom
                .get(*container)
                .map(|el| el.children.clone())
                .unwrap_or_default();
            dom.replace_children(*container, splice(&current, old, &new));
        });
        runs.push((*b, new));
    }
    for (s, node) in plan.nodes.iter().enumerate() {
        if let PNode::Element { children, .. } = node
            && let Some(&key) = s_keys[s].first()
        {
            let run = run_of(children);
            dom::with(|dom| dom.append(key, &run));
        }
    }
    let new_top = run_of(&plan.top);
    let mut result = None;
    match &top {
        Some((Some(container), old)) => dom::with(|dom| {
            let current = dom
                .get(*container)
                .map(|el| el.children.clone())
                .unwrap_or_default();
            dom.replace_children(*container, splice(&current, old, &new_top));
        }),
        Some((None, _)) => result = Some(new_top.clone()),
        None => {}
    }
    let placed: FxHashSet<Key> = s_keys.iter().flatten().copied().collect();
    let mut gone: Vec<Key> = extras;
    for &b in &plan.removed {
        gone.extend(keys.get(b).cloned().flatten().unwrap_or_default());
    }
    if let Some(detached) = detached {
        gone.extend(detached);
    }
    let gone: Vec<Key> = dom::with(|dom| {
        gone.into_iter()
            .filter(|k| !placed.contains(k) && dom.get(*k).is_some_and(|el| el.parent.is_none()))
            .collect()
    });
    dom::dispose(&gone);
    let built = plan.is_built();
    with_state(|state| {
        if let Some(inst) = state.inst(h) {
            inst.extras = created;
            for (b, run) in runs {
                if built {
                    inst.runs.remove(&b);
                } else {
                    inst.runs.insert(b, run);
                }
            }
            if top.is_some() && result.is_none() {
                inst.top = (!built).then_some(new_top);
            }
        }
    });
    result
}

macro_rules! creatable {
    ($($name:ident: $tag:ident),* $(,)?) => {
        /// The tags an edit may add without a rebuild: html.rs's.
        const CREATABLE: &[&str] = &[$(stringify!($name)),*];

        fn create(view: &'static View, tag: &str, attrs: &[(String, u32)]) -> Option<Node> {
            match tag {
                $(stringify!($name) => Some(create_as::<crate::elements::$tag>(view, attrs)),)*
                _ => None,
            }
        }
    };
}

creatable!(
    div: Div, span: Span, p: P, pre: Pre, h1: H1, h2: H2, h3: H3, h4: H4, h5: H5, h6: H6, strong: Strong, b: B, em: Em, i: I,
    cite: Cite, var: Var, dfn: Dfn, u: U, ins: Ins, s: S, del: Del, code: Code, kbd: Kbd, samp: Samp, mark: Mark, small: Small,
    sub: Sub, sup: Sup, abbr: Abbr, br: Br,
);

fn create_as<T: crate::elements::Tag>(view: &'static View, attrs: &[(String, u32)]) -> Node {
    let mut props = <crate::elements::ElementProps<T> as crate::props::Props>::builder();
    for (name, n) in attrs {
        props = match name.as_str() {
            "style" => props.style(style(view, *n, tarve_style::Style::new)),
            "class" => props.class(class(view, *n, "")),
            "className" => props.className(class(view, *n, "")),
            _ => props,
        };
    }
    props.into_node()
}

/// Applies `text`, an edit of some views: `{"views": [{"file", "line", "column", "result"}]}`.
/// Nothing changes when one of its parts cannot be applied.
pub(crate) fn apply_json(text: &str) -> Result<(), String> {
    let message: Value =
        serde_json::from_str(text).map_err(|error| format!("unreadable edit: {error}"))?;
    let mut edits = Vec::new();
    for view in message["views"].as_array().ok_or("an edit without views")? {
        let file = view["file"]
            .as_str()
            .ok_or("a view without its file")?
            .to_owned();
        let line = view["line"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or("a view without its line")?;
        let column = view["column"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or("a view without its column")?;
        if let Some(reason) = view["result"]["rebuild"].as_str() {
            return Err(reason.to_owned());
        }
        edits.push((file, line, column, Rc::new(Update::parse(&view["result"])?)));
    }
    apply(edits)
}

fn apply(edits: Vec<(String, u32, u32, Rc<Update>)>) -> Result<(), String> {
    // Which views ran, and the runs of each root a structure goes to.
    let mut found = Vec::new();
    for (file, line, column, update) in edits {
        let view = with_state(|state| {
            state
                .views
                .values()
                .find(|v| {
                    v.view.line == line && v.view.column == column && same_file(&file, v.view.file)
                })
                .map(|v| v.view)
        });
        match view {
            Some(view) => found.push((view, update)),
            None => with_state(|state| {
                state
                    .pending
                    .retain(|(f, l, c, _)| !(*l == line && *c == column && *f == file));
                state.pending.push((file, line, column, update));
            }),
        }
    }
    for (view, update) in &found {
        with_state(|state| -> Result<(), String> {
            let slots = &state.view(view).slots;
            for (n, value) in update.values() {
                let Some(slot) = slots.get(n as usize) else {
                    continue;
                };
                let now = slot.value.as_ref().or(slot.built.as_ref());
                if slot.mode == Mode::Plain && now.is_some_and(|now| now != value) {
                    return Err(format!(
                        "`{}` takes no reactive value: its literal changed ({value})",
                        slot.name
                    ));
                }
            }
            Ok(())
        })?;
    }
    let mut prepared = Vec::new();
    for (view, update) in &found {
        let (instances, old_plans) = with_state(|state| {
            let instances: Vec<(Instance, u32, bool)> = state
                .instances
                .iter()
                .enumerate()
                .filter_map(|(index, inst)| {
                    let inst = inst.as_ref()?;
                    (view_id(inst.view) == view_id(view)).then_some((
                        Instance {
                            index: index as u32,
                            generation: inst.generation,
                        },
                        inst.root,
                        inst.closed,
                    ))
                })
                .collect();
            (instances, state.view(view).plans.clone())
        });
        let mut plans: FxHashMap<u32, Rc<Plan>> = update
            .plans
            .iter()
            .map(|plan| (plan.root, plan.clone()))
            .collect();
        for (root, old) in &old_plans {
            plans.entry(*root).or_insert_with(|| Rc::new(old.built()));
        }
        for (h, root, closed) in instances {
            if let (Some(plan), true) = (plans.get(&root), closed) {
                prepared.push(prepare(h, plan, None)?);
            }
        }
    }
    for (view, update) in &found {
        let changed: Vec<Signal<u64>> = with_state(|state| {
            let state = state.view(view);
            let mut changed = Vec::new();
            for (n, value) in update.values() {
                let n = n as usize;
                if state.slots.len() <= n {
                    state.slots.resize_with(n + 1, SlotState::default);
                }
                let slot = &mut state.slots[n];
                let now = slot.value.as_ref().or(slot.built.as_ref());
                if now != Some(value) {
                    slot.value = Some(value.clone());
                    slot.style = None;
                    changed.extend(slot.version);
                }
            }
            for plan in &update.plans {
                if plan.is_built() {
                    state.plans.remove(&plan.root);
                } else {
                    state.plans.insert(plan.root, plan.clone());
                }
            }
            let kept: FxHashSet<u32> = update.plans.iter().map(|plan| plan.root).collect();
            state.plans.retain(|root, _| kept.contains(root));
            changed
        });
        crate::reactive::batch(|| {
            for signal in changed {
                if signal.is_alive() {
                    signal.update(|v| *v += 1);
                }
            }
        });
    }
    for prepared in prepared {
        commit(prepared, None);
    }
    Ok(())
}

static NOTIFY: std::sync::Mutex<Option<Box<dyn std::io::Write + Send>>> =
    std::sync::Mutex::new(None);

/// Tells `tarve dev` a line: an answer, or what it did not ask (a run built after an edit could not
/// take it, a frame with an edit showed).
fn notify(line: &str) {
    use std::io::Write as _;
    let mut writer = NOTIFY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(writer) = writer.as_mut() {
        let _ = writeln!(writer, "{line}");
        let _ = writer.flush();
    } else {
        eprintln!("tarve dev: {line}");
    }
}
/// Listens on `TARVE_DEV_HOT` when `tarve dev` set it: on the app thread, as the app starts.
pub(crate) fn start() {
    let Some(address) = std::env::var_os("TARVE_DEV_HOT") else {
        return;
    };
    let proxy = crate::proxy();
    let _ = std::thread::Builder::new()
        .name("tarve-hot".into())
        .spawn(move || {
            let listener = match platform::Listener::listen(&address.to_string_lossy()) {
                Ok(listener) => listener,
                Err(error) => {
                    eprintln!("tarve dev: hot reload is off: {error}");
                    return;
                }
            };
            while let Some(connection) = listener.accept() {
                serve(connection, &proxy);
            }
        });
}

fn serve(connection: platform::Connection, proxy: &crate::Proxy) {
    use std::io::BufRead as _;
    let Ok(writer) = connection.try_clone() else {
        return;
    };
    *NOTIFY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::new(writer));
    for line in std::io::BufReader::new(connection).lines() {
        let Ok(line) = line else { break };
        let id = serde_json::from_str::<Value>(&line)
            .ok()
            .and_then(|v| v["id"].as_u64())
            .unwrap_or(0);
        let (sender, receiver) = std::sync::mpsc::channel();
        proxy.post(move || {
            let result = apply_json(&line);
            if result.is_ok() {
                crate::timers::request_frame(move |_| notify(&format!("{{\"frame\":{id}}}")));
            }
            let _ = sender.send(result);
        });
        let answer = match receiver.recv_timeout(std::time::Duration::from_secs(30)) {
            Ok(Ok(())) => format!("{{\"id\":{id},\"ok\":true}}"),
            Ok(Err(reason)) => format!("{{\"id\":{id},\"rebuild\":{}}}", Value::String(reason)),
            Err(_) => format!("{{\"id\":{id},\"rebuild\":\"the app did not answer\"}}"),
        };
        notify(&answer);
    }
    *NOTIFY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
}

/// The main window's frame as the last run left it (`TARVE_DEV_STATE`), and asked to report its
/// own from now on.
pub(crate) fn restore_window(window: &mut tarve_native::host::WindowOptions) {
    let Some(path) = std::env::var_os("TARVE_DEV_STATE") else {
        return;
    };
    window.report_window_state = true;
    let Some(saved) = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    else {
        return;
    };
    let number = |key: &str| {
        saved[key]
            .as_f64()
            .filter(|n| n.is_finite() && n.abs() < 32_768.0)
    };
    if let (Some(x), Some(y), Some(width), Some(height)) =
        (number("x"), number("y"), number("width"), number("height"))
        && width > 0.0
        && height > 0.0
    {
        window.width = width.max(window.min_width);
        window.height = height.max(window.min_height);
        window.position = Some(tarve_native::host::WindowPosition::Coordinates {
            x,
            y,
            physical: saved["physical"] == true,
        });
        window.maximized |= saved["maximized"] == true;
    }
}

/// The main window moved, resized or (un)maximized: kept for the next run.
pub(crate) fn window_state(state: &tarve_native::host::WindowState) {
    let Some(path) = std::env::var_os("TARVE_DEV_STATE") else {
        return;
    };
    let saved = serde_json::json!({
        "x": state.x, "y": state.y, "width": state.width, "height": state.height,
        "maximized": state.maximized, "physical": state.physical,
    });
    let _ = std::fs::write(path, saved.to_string());
}

#[cfg(windows)]
mod platform {
    use std::io::{Error, Read, Result, Write};
    use std::sync::Arc;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, GetLastError,
        HANDLE, INVALID_HANDLE_VALUE, LocalFree,
    };
    use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OVERLAPPED, ReadFile, WriteFile};
    use windows_sys::Win32::System::IO::{GetOverlappedResult, OVERLAPPED};
    use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW};

    // Declared here rather than through windows-sys's `Win32_Security_Authorization` and
    // `Win32_System_Threading`, which would build windows-sys (and all that uses it) once more for
    // dev builds.
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl: *const u16,
            revision: u32,
            descriptor: *mut PSECURITY_DESCRIPTOR,
            size: *mut u32,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateEventW(
            attributes: *const SECURITY_ATTRIBUTES,
            manual_reset: i32,
            initial_state: i32,
            name: *const u16,
        ) -> HANDLE;
    }

    const PIPE_ACCESS_DUPLEX: u32 = 0x3;
    const FILE_FLAG_FIRST_PIPE_INSTANCE: u32 = 0x80000;
    const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x8;
    const SDDL_REVISION_1: u32 = 1;

    struct Pipe(HANDLE);

    // SAFETY: a pipe handle is usable from any thread, and opened for overlapped I/O, a write on
    // it may run while a read waits.
    unsafe impl Send for Pipe {}
    unsafe impl Sync for Pipe {}

    impl Drop for Pipe {
        fn drop(&mut self) {
            // SAFETY: the handle is this pipe's own, closed once.
            unsafe { CloseHandle(self.0) };
        }
    }

    /// A connection, read on the pipe's thread and written from the app's: its instance is opened
    /// for overlapped I/O, as on one opened for synchronous I/O a write waits for the read pending.
    pub struct Connection(Arc<Pipe>);

    impl Connection {
        pub fn try_clone(&self) -> Result<Self> {
            Ok(Self(self.0.clone()))
        }
    }

    impl Read for Connection {
        fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
            let handle = self.0.0;
            let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
            // SAFETY: `buf` outlives the operation, which `overlapped` waits for.
            match overlapped(handle, |o| unsafe {
                ReadFile(handle, buf.as_mut_ptr(), len, std::ptr::null_mut(), o)
            }) {
                Err(error) if error.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) => Ok(0),
                result => result,
            }
        }
    }

    impl Write for Connection {
        fn write(&mut self, buf: &[u8]) -> Result<usize> {
            let handle = self.0.0;
            let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
            // SAFETY: `buf` outlives the operation, which `overlapped` waits for.
            overlapped(handle, |o| unsafe {
                WriteFile(handle, buf.as_ptr(), len, std::ptr::null_mut(), o)
            })
        }

        fn flush(&mut self) -> Result<()> {
            Ok(())
        }
    }

    /// Starts one overlapped operation on `handle` and waits for it to end: the bytes it moved.
    fn overlapped(handle: HANDLE, start: impl FnOnce(*mut OVERLAPPED) -> i32) -> Result<usize> {
        // SAFETY: a manual-reset event of no name, closed below.
        let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if event.is_null() {
            return Err(Error::last_os_error());
        }
        // SAFETY: all zeros is an OVERLAPPED at offset 0; its event is set next.
        let mut operation: OVERLAPPED = unsafe { std::mem::zeroed() };
        operation.hEvent = event;
        let mut moved = 0u32;
        // SAFETY: `operation` stays where it is until the wait below sees the operation end.
        let result = if start(&mut operation) != 0 || unsafe { GetLastError() } == ERROR_IO_PENDING
        {
            if unsafe { GetOverlappedResult(handle, &operation, &mut moved, 1) } != 0 {
                Ok(moved as usize)
            } else {
                Err(Error::last_os_error())
            }
        } else {
            Err(Error::last_os_error())
        };
        // SAFETY: the event created above, not used after.
        unsafe { CloseHandle(event) };
        result
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    /// One instance of the pipe, open to its owner alone (the user running the app).
    fn create(name: &[u16], first: bool) -> std::io::Result<HANDLE> {
        let sddl = wide("D:P(A;;GA;;;OW)");
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: `sddl` is NUL-terminated; the descriptor is freed below.
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let mode = PIPE_ACCESS_DUPLEX
            | FILE_FLAG_OVERLAPPED
            | if first {
                FILE_FLAG_FIRST_PIPE_INSTANCE
            } else {
                0
            };
        // SAFETY: `name` is NUL-terminated and `attributes` lives through the call.
        let handle = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                mode,
                PIPE_REJECT_REMOTE_CLIENTS,
                255,
                65536,
                65536,
                0,
                &attributes,
            )
        };
        let error = std::io::Error::last_os_error();
        // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe { LocalFree(descriptor) };
        if handle == INVALID_HANDLE_VALUE {
            return Err(error);
        }
        Ok(handle)
    }

    /// Keeps one instance waiting, so the name stays the app's between connections.
    pub struct Listener {
        name: Vec<u16>,
        next: std::cell::Cell<HANDLE>,
    }

    impl Listener {
        pub fn listen(address: &str) -> std::io::Result<Self> {
            let name = wide(address);
            let next = create(&name, true)?;
            Ok(Self {
                name,
                next: std::cell::Cell::new(next),
            })
        }

        pub fn accept(&self) -> Option<Connection> {
            let pipe = Pipe(self.next.get());
            // SAFETY: an instance this listener created.
            let connected = match overlapped(pipe.0, |o| unsafe { ConnectNamedPipe(pipe.0, o) }) {
                Ok(_) => true,
                Err(error) => error.raw_os_error() == Some(ERROR_PIPE_CONNECTED as i32),
            };
            self.next.set(create(&self.name, false).ok()?);
            if !connected {
                return self.accept();
            }
            Some(Connection(Arc::new(pipe)))
        }
    }
}

#[cfg(unix)]
mod platform {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};

    pub type Connection = UnixStream;

    pub struct Listener(UnixListener);

    impl Listener {
        /// In a folder of this user's alone (`tarve dev` makes one, 0700), so no one else connects.
        pub fn listen(address: &str) -> std::io::Result<Self> {
            let path = std::path::Path::new(address);
            let folder = std::fs::metadata(
                path.parent()
                    .ok_or_else(|| std::io::Error::other("no folder"))?,
            )?;
            // SAFETY: plain call.
            let uid = unsafe { libc::getuid() };
            if folder.uid() != uid || folder.permissions().mode() & 0o077 != 0 {
                return Err(std::io::Error::other(format!(
                    "{address}: its folder is not this user's alone"
                )));
            }
            Ok(Self(UnixListener::bind(path)?))
        }

        pub fn accept(&self) -> Option<Connection> {
            loop {
                match self.0.accept() {
                    Ok((stream, _)) => return Some(stream),
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => return None,
                }
            }
        }
    }
}

/// What the tests read of a view that ran.
#[cfg(feature = "testing")]
pub mod testing {
    use super::*;

    /// The view the first run still alive on this thread opened: an app's outermost.
    pub fn first_view() -> Option<(&'static str, u32, u32)> {
        with_state(|state| {
            state
                .instances
                .iter()
                .flatten()
                .next()
                .map(|inst| (inst.view.file, inst.view.line, inst.view.column))
        })
    }

    /// Every view that ran on this thread, by where it is.
    pub fn views() -> Vec<(&'static str, u32, u32)> {
        let mut views: Vec<_> = with_state(|state| {
            state
                .views
                .values()
                .map(|v| (v.view.file, v.view.line, v.view.column))
                .collect()
        });
        views.sort_unstable();
        views
    }

    /// Applies `result` (`__hot!(plan ..)`'s) to the view at `file`, `line`, `column`.
    pub fn apply(file: &str, line: u32, column: u32, result: &str) -> Result<(), String> {
        let message = format!(
            "{{\"views\":[{{\"file\":{},\"line\":{line},\"column\":{column},\"result\":{result}}}]}}",
            Value::String(file.to_owned())
        );
        apply_json(&message)
    }
}

#[cfg(test)]
mod tests {
    /// `CREATABLE` is html.rs's `intrinsic!` list.
    #[test]
    fn creatable_tags_are_html_rs() {
        let html = include_str!("elements/html.rs");
        let block = html
            .split("crate::elements::intrinsic! {")
            .nth(1)
            .and_then(|rest| rest.split("\n}").next())
            .expect("the intrinsic! block");
        let tags: Vec<&str> = block
            .lines()
            .filter_map(|line| {
                let line = line.trim();
                let (name, rest) = line.split_once(':')?;
                (!line.starts_with("///") && rest.trim_start().split(' ').nth(1) == Some("="))
                    .then_some(name)
            })
            .collect();
        assert_eq!(super::CREATABLE.to_vec(), tags);
    }
}

#[cfg(all(test, windows))]
mod pipe_tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::time::Duration;

    /// A line written while the connection's read waits goes out at once: the app thread reports a
    /// frame while the pipe's thread waits for the next edit.
    #[test]
    fn a_write_goes_out_while_a_read_waits() {
        let name = format!(r"\\.\pipe\tarve-hot-test-{}", std::process::id());
        let listener = super::platform::Listener::listen(&name).unwrap();
        let client = std::thread::spawn(move || {
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(name)
        });
        let mut writer = listener.accept().unwrap();
        let mut client = client.join().unwrap().unwrap();
        let mut reader = writer.try_clone().unwrap();
        let waiting = std::thread::spawn(move || reader.read(&mut [0; 1]).unwrap());
        // Time for the reader to be in its read.
        std::thread::sleep(Duration::from_millis(100));
        let (sent, written) = std::sync::mpsc::channel();
        std::thread::spawn(move || sent.send(writer.write_all(b"{\"frame\":1}\n").is_ok()));
        assert_eq!(
            written.recv_timeout(Duration::from_secs(5)),
            Ok(true),
            "the write waited for the read"
        );
        let mut line = String::new();
        BufReader::new(&mut client).read_line(&mut line).unwrap();
        assert_eq!(line, "{\"frame\":1}\n");
        client.write_all(b"x").unwrap();
        assert_eq!(waiting.join().unwrap(), 1);
    }
}
