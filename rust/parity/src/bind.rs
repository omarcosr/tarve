//! The reactive check (tests/reactive.rs): what the generated cases (src/reactive/*.rs, written by
//! rust/parity/generate.ts) bind a prop with, and how two Rust documents of one view are compared.
//!
//! A case is a fixture's base with props bound to `phase: Signal<usize>`, as an app binds one: A
//! while `phase` is 0 and B after (`bind`), or B in some phases only (`bind_in`, the pair cases:
//! a prop and a reactive `style` changing in turn). Markup and class text are closures written
//! out. Each value is written as the attribute would be written in place (an object literal built
//! as `view!` builds one, `object_value`) and converted as its setter converts it: a `Prop<T>`, a
//! style, a view or a slider value read again each time `phase` changes. An absent case binds the
//! prop to nothing while `phase` is 0 (`absent`, behind the `absent` feature: the runtime has no
//! way yet to leave a prop out reactively).

use serde_json::Value;
use std::collections::HashMap;
use std::rc::Rc;
use tarve::__private::{Component, Props};
use tarve::components::{IntoToggleGroupValue, SliderNumber, SliderValue, ToggleGroupValue};
use tarve::object::{FromList, FromMap, FromOptions, Member};
use tarve::style::{AnyKey, ClassProp, StyleProp, ToStyle};
use tarve::{BoundStyle, IntoProp, Node, Prop, Signal, Style, View};

pub use tarve::__private::ObjectExt;

/// One case of a generated module.
pub struct Case {
    /// The views of the case's props by index (`None` when the build left them out:
    /// `TARVE_PARITY_REACTIVE_SKIP`, or an absent case without the `absent` feature).
    pub view: fn(usize, Signal<usize>) -> Option<Node>,
    pub index: usize,
    /// The view an absent case's first document must equal (the base without the prop): an index of
    /// `view`, or `None` for the module's `base`.
    pub fresh: Option<usize>,
    pub absent: bool,
    /// The phases it goes through: mounted at the first, then set to each next one, where its
    /// document must equal a fresh mount at that phase (`[0, 1, 0]`: A, B and back).
    pub steps: &'static [usize],
    /// `Surface.prop: A -> B` (or `absent -> A`), as rust/parity/reactive.tsx names it.
    pub name: &'static str,
}

/// A prop bound to the phase signal: `b` while it is one of `phases`, `a` otherwise. Its setter
/// converts it as it converts each value written in place: a `Prop<T>` (`T` is what the setter
/// takes), a style, a view, a slider value.
pub struct Bound<A, B> {
    phase: Signal<usize>,
    phases: &'static [usize],
    a: A,
    b: B,
}

/// `a` while `phase` is 0, `b` after.
pub fn bind<A, B>(phase: Signal<usize>, a: A, b: B) -> Bound<A, B> {
    bind_in(phase, &[1], a, b)
}

/// `b` while `phase` is one of `phases`, `a` otherwise.
pub fn bind_in<A, B>(phase: Signal<usize>, phases: &'static [usize], a: A, b: B) -> Bound<A, B> {
    Bound {
        phase,
        phases,
        a,
        b,
    }
}

impl<A, B> Bound<A, B> {
    /// `a` or `b` as one reading `phase` picks them, each converted to `T` first.
    fn read<T: Clone + 'static>(
        self,
        convert_a: impl FnOnce(A) -> T,
        convert_b: impl FnOnce(B) -> T,
    ) -> impl Fn() -> T + 'static {
        let Bound {
            phase,
            phases,
            a,
            b,
        } = self;
        let (a, b) = (convert_a(a), convert_b(b));
        move || {
            if phases.contains(&phase.get()) {
                b.clone()
            } else {
                a.clone()
            }
        }
    }
}

impl<T: Clone + 'static, A: IntoProp<Prop<T>>, B: IntoProp<Prop<T>>> IntoProp<Prop<T>>
    for Bound<A, B>
{
    fn into_prop(self) -> Prop<T> {
        let read = self.read(|a| a.into_prop(), |b| b.into_prop());
        Prop::Dynamic(Rc::new(move || read().get()))
    }
}

/// A whole style read again as `phase` changes (`style={move || …}`).
impl IntoProp<StyleProp> for Bound<Style, Style> {
    fn into_prop(self) -> StyleProp {
        self.read(|a| a, |b| b).into_prop()
    }
}

/// A prop taking a view (a child, a number, markup): a closure child.
impl<A: View + Clone + 'static, B: View + Clone + 'static> View for Bound<A, B> {
    fn into_node(self) -> Node {
        let Bound {
            phase,
            phases,
            a,
            b,
        } = self;
        (move || {
            if phases.contains(&phase.get()) {
                b.clone().into_node()
            } else {
                a.clone().into_node()
            }
        })
        .into_node()
    }
}

#[doc(hidden)]
pub struct BoundValue;

/// A slider's value, as a closure giving its number.
impl<N: SliderNumber> SliderValue<BoundValue, N> for Bound<N, N> {
    fn into_value(self) -> Prop<f64> {
        let read = self.read(|a| a, |b| b);
        Prop::Dynamic(Rc::new(move || read().to_f64()))
    }
}

/// A ToggleGroup's value (a string or a list).
impl<A: Into<ToggleGroupValue>, B: Into<ToggleGroupValue>> IntoToggleGroupValue<BoundValue>
    for Bound<A, B>
{
    fn into_value(self) -> Prop<ToggleGroupValue> {
        Prop::Dynamic(Rc::new(self.read(Into::into, Into::into)))
    }
}

/// A flat style object: `phase_style(|s| s.set(style_key("padding"), 4))`.
pub fn phase_style(set: impl FnOnce(BoundStyle) -> BoundStyle) -> Style {
    set(BoundStyle::new()).to_style()
}

/// The style key markup names `name`.
pub fn style_key(name: &str) -> AnyKey {
    tarve::style::key(name).unwrap_or_else(|| panic!("no style key {name}"))
}

/// The builder `view!` gives the setters of tag `C` (a component, or `::tarve::elements::div`).
type Builder<C, M> = <<C as Component<M>>::Props as Props>::Builder;
type Member_<C, M, const K: u64> = <Builder<C, M> as Member<K>>::Value;
type Options<C, M, const K: u64> = <Member_<C, M, K> as FromOptions>::Options;
type List<C, M, const K: u64> = <Member_<C, M, K> as FromList>::List;

/// What an object literal given to prop `K` of tag `C` builds, as `view!` builds it in place.
pub fn object_value<const K: u64, C, M>(
    _tag: C,
    set: impl FnOnce(Options<C, M, K>) -> Options<C, M, K>,
) -> Member_<C, M, K>
where
    C: Component<M>,
    Builder<C, M>: Member<K>,
    Member_<C, M, K>: FromOptions,
{
    FromOptions::from_options(set(Default::default()))
}

/// What an array holding object literals given to prop `K` of tag `C` builds.
pub fn list_value<const K: u64, C, M>(
    _tag: C,
    set: impl FnOnce(List<C, M, K>) -> List<C, M, K>,
) -> Member_<C, M, K>
where
    C: Component<M>,
    Builder<C, M>: Member<K>,
    Member_<C, M, K>: FromList,
{
    FromList::from_list(set(Default::default()))
}

type Map<C, M, const K: u64> = <Member_<C, M, K> as FromMap>::Map;

/// What an object literal given to map prop `K` of tag `C` builds (`uniforms={{ time: 1 }}`, its
/// keys data), as `view!` builds it in place.
pub fn map_value<const K: u64, C, M>(
    _tag: C,
    set: impl FnOnce(Map<C, M, K>) -> Map<C, M, K>,
) -> Member_<C, M, K>
where
    C: Component<M>,
    Builder<C, M>: Member<K>,
    Member_<C, M, K>: FromMap,
{
    FromMap::from_map(set(Default::default()))
}

/// A prop absent while `phase` is 0, `a` after.
pub struct Absent<A> {
    phase: Signal<usize>,
    a: A,
}

pub fn absent<A>(phase: Signal<usize>, a: A) -> Absent<A> {
    Absent { phase, a }
}

/// A prop taking `Prop<T>` left out: what the runtime must be able to bind.
#[cfg(feature = "absent")]
impl<T: Clone + 'static, A: IntoProp<Prop<T>>> IntoProp<Prop<T>> for Absent<A> {
    fn into_prop(self) -> Prop<T> {
        let Absent { phase, a } = self;
        let a: Prop<T> = a.into_prop();
        let stand_in = tarve::prelude::untrack(|| a.get());
        crate::adapter::maybe(move || (phase.get() != 0).then(|| a.get()), stand_in)
    }
}

/// No classes while absent, as TSX's `class={undefined}`.
impl<A: Into<String>> IntoProp<ClassProp> for Absent<A> {
    fn into_prop(self) -> ClassProp {
        let Absent { phase, a } = self;
        let a: String = a.into();
        ClassProp::Text(Prop::Dynamic(Rc::new(move || {
            if phase.get() == 0 {
                String::new()
            } else {
                a.clone()
            }
        })))
    }
}

/// A view prop (a child, a number, markup) that is nothing while absent.
impl<A: View + Clone + 'static> View for Absent<A> {
    fn into_node(self) -> Node {
        let Absent { phase, a } = self;
        (move || (phase.get() != 0).then(|| a.clone().into_node())).into_node()
    }
}

/// No style while absent, as TSX's `style={undefined}`.
impl IntoProp<StyleProp> for Absent<Style> {
    fn into_prop(self) -> StyleProp {
        let Absent { phase, a } = self;
        StyleProp::Dynamic(Rc::new(move || {
            if phase.get() == 0 {
                Style::new()
            } else {
                a.clone()
            }
        }))
    }
}

/// Markup shown once `phase` is not 0: a view that is nothing while absent.
pub fn absent_view<F: Fn() -> Node + 'static>(
    phase: Signal<usize>,
    view: F,
) -> impl Fn() -> Option<Node> + 'static {
    move || (phase.get() != 0).then(&view)
}

/// The first place two documents of one view differ (`root.children[1].style.width: 4 != 5`), or
/// none. Ids the runtime makes (a node's arena id `12.3` that is no markup id, `use_id`'s
/// `tarve-4`, and ids a component derives from one, `tarve-4-trigger`) may differ between two
/// mounts: each is compared by what it names, one id of the first always the same id of the second
/// and back (a derived id by its `tarve-N` and the same rest).
pub fn first_difference(want: &Value, got: &Value) -> Option<String> {
    let mut ids = Ids::default();
    collect(want, &mut ids.want_nodes);
    collect(got, &mut ids.got_nodes);
    pair(want, got, &mut ids);
    walk(want, got, "", &mut ids)
}

#[derive(Default)]
struct Ids {
    want_nodes: Vec<String>,
    got_nodes: Vec<String>,
    forward: HashMap<String, String>,
    back: HashMap<String, String>,
}

impl Ids {
    fn made(nodes: &[String], id: &str) -> bool {
        use_id(id).is_some()
            || (id
                .split_once('.')
                .is_some_and(|(i, g)| i.parse::<u32>().is_ok() && g.parse::<u32>().is_ok())
                && nodes.iter().any(|n| n == id))
    }

    /// Whether `want` and `got` name the same thing; the first time either is seen, they do. Two
    /// ids derived from `use_id` ones do when their `tarve-N` do and the rest is the same.
    fn same(&mut self, want: &str, got: &str) -> bool {
        if let (Some((w, w_rest)), Some((g, g_rest))) = (use_id(want), use_id(got)) {
            return w_rest == g_rest && self.same_id(w, g);
        }
        self.same_id(want, got)
    }

    fn same_id(&mut self, want: &str, got: &str) -> bool {
        match (self.forward.get(want), self.back.get(got)) {
            (Some(mapped), _) => mapped == got,
            (None, Some(owner)) => owner == want,
            (None, None) => {
                self.forward.insert(want.to_string(), got.to_string());
                self.back.insert(got.to_string(), want.to_string());
                true
            }
        }
    }
}

/// `tarve-4` and `""` for a `use_id` id, `tarve-4` and `-trigger` for one derived from it.
fn use_id(id: &str) -> Option<(&str, &str)> {
    let digits = id.strip_prefix("tarve-")?;
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    let rest = &digits[end..];
    (end > 0 && (rest.is_empty() || rest.starts_with('-'))).then(|| id.split_at(6 + end))
}

fn is_node(value: &Value) -> bool {
    value.get("id").is_some_and(Value::is_string) && value.get("kind").is_some_and(Value::is_string)
}

fn collect(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            if is_node(value) {
                out.push(map["id"].as_str().unwrap_or_default().to_string());
            }
            map.values().for_each(|v| collect(v, out));
        }
        Value::Array(items) => items.iter().for_each(|v| collect(v, out)),
        _ => {}
    }
}

/// Pairs the made ids of nodes at the same place, before any reference to one is compared.
fn pair(want: &Value, got: &Value, ids: &mut Ids) {
    match (want, got) {
        (Value::Object(a), Value::Object(b)) => {
            if is_node(want) && is_node(got) {
                let (x, y) = (
                    a["id"].as_str().unwrap_or_default(),
                    b["id"].as_str().unwrap_or_default(),
                );
                if Ids::made(&ids.want_nodes, x) && Ids::made(&ids.got_nodes, y) {
                    ids.same(x, y);
                }
            }
            for (key, value) in a {
                if let Some(other) = b.get(key) {
                    pair(value, other, ids);
                }
            }
        }
        (Value::Array(a), Value::Array(b)) => a.iter().zip(b).for_each(|(x, y)| pair(x, y, ids)),
        _ => {}
    }
}

fn walk(want: &Value, got: &Value, path: &str, ids: &mut Ids) -> Option<String> {
    let here = |why: String| {
        Some(format!(
            "{}: {why}",
            if path.is_empty() { "document" } else { path }
        ))
    };
    match (want, got) {
        (Value::Object(a), Value::Object(b)) => {
            let mut keys: Vec<&String> = a
                .keys()
                .chain(b.keys().filter(|k| !a.contains_key(*k)))
                .collect();
            // A node's identity before its fields.
            keys.sort_by_key(|k| {
                (
                    k.as_str() != "id",
                    k.as_str() != "kind",
                    k.as_str() != "children",
                )
            });
            for key in keys {
                let at = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                match (a.get(key), b.get(key)) {
                    (Some(x), Some(y)) => {
                        if let Some(difference) = walk(x, y, &at, ids) {
                            return Some(difference);
                        }
                    }
                    (Some(x), None) => return Some(format!("{at}: {x} != (missing)")),
                    (None, Some(y)) => return Some(format!("{at}: (missing) != {y}")),
                    (None, None) => {}
                }
            }
            None
        }
        (Value::Array(a), Value::Array(b)) => {
            for (index, (x, y)) in a.iter().zip(b).enumerate() {
                if let Some(difference) = walk(x, y, &format!("{path}[{index}]"), ids) {
                    return Some(difference);
                }
            }
            (a.len() != b.len()).then(|| format!("{path}: {} items != {}", a.len(), b.len()))
        }
        (Value::String(x), Value::String(y))
            if Ids::made(&ids.want_nodes, x) && Ids::made(&ids.got_nodes, y) =>
        {
            if ids.same(x, y) {
                None
            } else {
                here(format!("{x} != {y} (another node)"))
            }
        }
        _ if want == got => None,
        _ => here(format!("{want} != {got}")),
    }
}
