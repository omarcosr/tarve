//! Props: what a component or element attribute takes (`IntoProp`: a prop of type `T` takes a `T`
//! or a value converting to it; a `Prop<T>` also takes a `Signal<T>`, a `Computed<T>` or a
//! closure returning a `T`, those three reactive, and an `Option`, `None` leaving it out),
//! how markup builds them (`Props`, `Build`), and the component shapes a tag may name
//! (`Component`: `fn() -> impl View` or `fn(P) -> impl View`).
//!
//! Differs from TSX: `Children` are built once (`{children}`, `children.build()`), so children shown again each time (a `{move || ..}` region, `Show`) are a `ChildrenFn`, where TSX renders its children element anew.
use crate::dom::Node;
use crate::reactive::{Computed, Signal, enter_component, exit_component, untrack};
use crate::style::{Style, StyleValue};
use crate::view::{Markup, View};
use serde_json::Value;
use std::borrow::Cow;
use std::marker::PhantomData;
use std::rc::Rc;

/// Which conversion an `IntoStyleValue`/`IntoFallback` impl is: they differ only so their impls
/// never overlap; inference picks the one that applies.
pub mod markers {
    pub struct Plain;
    pub struct FromSignal;
    pub struct FromComputed;
    pub struct Reactive;
    pub struct Nested;
    pub struct Composite;
    /// Markup written as the value (`view::Markup`).
    pub struct Written;
}

/// A prop's value: fixed, or read again (and bound) each time what it reads changes.
pub enum Prop<T> {
    Static(T),
    Dynamic(Rc<dyn Fn() -> T>),
}

impl<T: Clone> Prop<T> {
    /// The value now (a dynamic one read, and tracked by the running computation).
    pub fn get(&self) -> T {
        match self {
            Self::Static(value) => value.clone(),
            Self::Dynamic(read) => read(),
        }
    }

    /// The value now, `None` while the prop is left out (`Prop::maybe`).
    pub fn present(&self) -> Option<T> {
        match self {
            Self::Static(value) => Some(value.clone()),
            Self::Dynamic(read) => present(&**read),
        }
    }

    /// The value now, `default` (the one the prop has when not given) while it is left out.
    pub fn get_or(&self, default: T) -> T {
        self.present().unwrap_or(default)
    }

    /// The prop with `default` (the one it has when not given) while it is left out: what a
    /// composite holding `Option<Prop<T>>` reads, `prop.map_or(Prop::Static(d), |p| p.or(d))`.
    /// A fixed prop stays as it is.
    pub fn with_default(self, default: T) -> Self
    where
        T: 'static,
    {
        match self {
            Self::Static(value) => Self::Static(value),
            Self::Dynamic(read) => Self::Dynamic(Rc::new(move || {
                present(&*read).unwrap_or_else(|| default.clone())
            })),
        }
    }

    /// A composite's `Option<Prop<T>>` as one prop holding `default` (TSX's, the one it has when
    /// not given) while it is not given or left out: `Prop::given_or(state.width, 248.0)`.
    pub fn given_or(prop: Option<Self>, default: T) -> Self
    where
        T: 'static,
    {
        match prop {
            Some(prop) => prop.with_default(default),
            None => Self::Static(default),
        }
    }

    /// A composite's optional `Option<Prop<T>>` as one prop: `None` while it is not given or left
    /// out (TSX's `value?: string`).
    pub fn given(prop: Option<Self>) -> Prop<Option<T>>
    where
        T: 'static,
    {
        match prop {
            Some(Self::Static(value)) => Prop::Static(Some(value)),
            Some(Self::Dynamic(read)) => Prop::Dynamic(Rc::new(move || present(&*read))),
            None => Prop::Static(None),
        }
    }
}

thread_local! {
    /// A `Prop::maybe` was read while left out (`present` asks).
    static ABSENT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl<T: 'static> Prop<T> {
    /// A prop left out while `read` gives `None`, as TSX's `prop={cond ? value : undefined}`: as
    /// if it were not given then. An element's own props follow it (no attribute, the style key's
    /// fallback, no class, an id of its own); a composite reads it with `get_or(default)`,
    /// `with_default` or `present`. Read as a plain value (`get`) it gives `T::default()` then, and
    /// so does what is derived from it (`map`), which reads as left out too. A prop given an
    /// `Option`, plain or from a closure, is one (`IntoProp`).
    pub fn maybe(read: impl Fn() -> Option<T> + 'static) -> Self
    where
        T: Default,
    {
        Self::Dynamic(Rc::new(move || {
            read().unwrap_or_else(|| left_out(T::default))
        }))
    }

    /// `maybe` for a type with no `Default`: `stand_in` is what a plain read gives while it is left
    /// out.
    pub fn maybe_or(read: impl Fn() -> Option<T> + 'static, stand_in: T) -> Self
    where
        T: Clone,
    {
        Self::Dynamic(Rc::new(move || {
            read().unwrap_or_else(|| left_out(|| stand_in.clone()))
        }))
    }
}

/// A `Prop::maybe` read while left out: `present` sees it.
fn left_out<T>(stand_in: impl FnOnce() -> T) -> T {
    ABSENT.with(|absent| absent.set(true));
    stand_in()
}

/// `read`'s value, `None` when a `Prop::maybe` it read was left out.
pub(crate) fn present<T>(read: &dyn Fn() -> T) -> Option<T> {
    let outer = ABSENT.with(|absent| absent.replace(false));
    let value = read();
    let absent = ABSENT.with(|absent| absent.replace(outer));
    (!absent).then_some(value)
}

impl<T> Prop<T> {
    pub fn is_dynamic(&self) -> bool {
        matches!(self, Self::Dynamic(_))
    }

    /// The prop with its value converted.
    pub fn map<U: 'static>(self, f: impl Fn(T) -> U + 'static) -> Prop<U>
    where
        T: 'static,
    {
        match self {
            Self::Static(value) => Prop::Static(f(value)),
            Self::Dynamic(read) => Prop::Dynamic(Rc::new(move || f(read()))),
        }
    }
}

impl<T: Clone + 'static> Prop<T> {
    /// Both props as one: fixed when both are.
    pub(crate) fn zip<U: Clone + 'static>(self, other: Prop<U>) -> Prop<(T, U)> {
        match (self, other) {
            (Self::Static(a), Prop::Static(b)) => Prop::Static((a, b)),
            (a, b) => Prop::Dynamic(Rc::new(move || (a.get(), b.get()))),
        }
    }
}

impl Prop<bool> {
    /// Either: fixed when the answer is (`true` on a side) or both sides are.
    pub(crate) fn or(self, other: Prop<bool>) -> Prop<bool> {
        match (self, other) {
            (Self::Static(true), _) | (_, Self::Static(true)) => Self::Static(true),
            (Self::Static(false), other) | (other, Self::Static(false)) => other,
            (Self::Dynamic(a), Self::Dynamic(b)) => Self::Dynamic(Rc::new(move || a() || b())),
        }
    }
}

impl<T: Clone> Clone for Prop<T> {
    fn clone(&self) -> Self {
        match self {
            Self::Static(value) => Self::Static(value.clone()),
            Self::Dynamic(read) => Self::Dynamic(read.clone()),
        }
    }
}

/// What a prop of type `T` takes: a `T`, or a value converting to it (`&str` for a `String`, an
/// integer for an `f64`). A `Prop<T>` takes those, and a `Signal<T>`, a `Computed<T>` or a
/// closure returning a `T` (`PropRead`), which make it reactive. An `Option<T>`
/// takes a `T`.
///
/// A `Prop<T>` also takes an `Option` of what it takes, plain or from a closure: `None` leaves
/// the prop out, as if it were not given (`variant={on.then_some("secondary")}`; `Prop::maybe`).
/// A prop whose type is an `Option` already takes its own `None`.
///
/// A plain value becomes a `Prop<T>` through an impl for its type (the scalars, strings,
/// `Value`, `Style`, `Vec<T>`, `Option<T>`): a blanket one would overlap the closure impl. A
/// type of the app's gets one with `impl IntoProp<Prop<Mine>> for Mine`.
#[diagnostic::on_unimplemented(
    message = "a `{T}` prop takes no `{Self}`",
    label = "a `{Self}` where a `{T}` is taken",
    note = "a prop takes a value of its type or one converting to it; a `Prop<T>` also a signal of a `T` or a closure returning one"
)]
pub trait IntoProp<T> {
    fn into_prop(self) -> T;

    /// A fixed `None` leaving a `Prop<T>` out: a setter given it returns as if it were not
    /// written (`props!`), at no cost.
    #[doc(hidden)]
    fn is_left_out(&self) -> bool {
        false
    }
}

impl<T> IntoProp<T> for T {
    fn into_prop(self) -> T {
        self
    }
}

impl<T> IntoProp<Option<T>> for T {
    fn into_prop(self) -> Option<T> {
        Some(self)
    }
}

impl<T: Clone + 'static> IntoProp<Prop<T>> for Signal<T> {
    fn into_prop(self) -> Prop<T> {
        Prop::Dynamic(Rc::new(move || self.get()))
    }
}

impl<T: Clone + 'static> IntoProp<Prop<T>> for Computed<T> {
    fn into_prop(self) -> Prop<T> {
        Prop::Dynamic(Rc::new(move || self.get()))
    }
}

impl<T, R: PropRead<T>, F: Fn() -> R + 'static> IntoProp<Prop<T>> for F {
    fn into_prop(self) -> Prop<T> {
        Prop::Dynamic(Rc::new(move || self().read_as()))
    }
}

/// What a closure given for a `Prop<T>` returns, read each time it runs: a `T`, or an `Option`
/// of what the prop takes, which leaves it out while it is `None`.
#[diagnostic::on_unimplemented(
    message = "a closure for a `{T}` prop returns no `{Self}`",
    label = "returns a `{Self}` where a `{T}` is taken",
    note = "a closure for a prop returns a `{T}`, or an `Option` of what the prop takes (`None` leaves it out)"
)]
pub trait PropRead<T> {
    fn read_as(self) -> T;
}

impl<T> PropRead<T> for T {
    fn read_as(self) -> T {
        self
    }
}

/// `None` leaves the prop out (`Prop::maybe`). No `Option` is a `StandIn`, so a prop whose type
/// is an `Option` takes its own `None` instead.
impl<T: StandIn, U: IntoPropValue<T>> PropRead<T> for Option<U> {
    fn read_as(self) -> T {
        <Self as IntoPropValue<T>>::into_prop_value(self)
    }
}

/// A value a `T` prop takes: a `T`, a value converting to one (`&str` for a `String`, an integer
/// for an `f64`), or an `Option` of either, which leaves the prop out while it is `None`. A type of
/// the app's converting to `T` gets one with `impl IntoPropValue<T> for Mine`.
#[diagnostic::on_unimplemented(
    message = "a `{T}` prop takes no `{Self}`",
    label = "a `{Self}` where a `{T}` is taken",
    note = "a prop takes a `{T}`, a value converting to one, or an `Option` of either (`None` leaves the prop out)"
)]
pub trait IntoPropValue<T> {
    fn into_prop_value(self) -> T;
}

impl<T> IntoPropValue<T> for T {
    fn into_prop_value(self) -> T {
        self
    }
}

/// `None` leaves the prop out (`Prop::maybe`). No `Option` is a `StandIn`, so a prop whose type
/// is an `Option` takes its own `None` instead.
impl<T: StandIn, U: IntoPropValue<T>> IntoPropValue<T> for Option<U> {
    fn into_prop_value(self) -> T {
        match self {
            Some(value) => value.into_prop_value(),
            None => left_out(T::stand_in),
        }
    }
}

/// A fixed `None` is not written: the setter returns (`is_left_out`). Where a setter takes it
/// anyway, it is a prop left out for good, read as `Prop::maybe`'s.
impl<T: StandIn + 'static, U: IntoPropValue<T>> IntoProp<Prop<T>> for Option<U> {
    fn into_prop(self) -> Prop<T> {
        match self {
            Some(value) => Prop::Static(value.into_prop_value()),
            None => Prop::Dynamic(Rc::new(|| left_out(T::stand_in))),
        }
    }

    fn is_left_out(&self) -> bool {
        self.is_none()
    }
}

/// What a plain read (`Prop::get`) of a prop gives while an `Option` leaves it out: a type a prop
/// may be left out of has one. `present`, `get_or` and `with_default` tell it from a given value.
#[diagnostic::on_unimplemented(
    message = "a `Prop<{Self}>` takes no `Option` of this value: `{Self}` is no `StandIn`",
    label = "an `Option` where a `{Self}` is taken",
    note = "for a `Prop<Option<Y>>`, `Some(x)` needs `x` of type `Y` (an `Option` of another type is read as leaving the prop out, which only a `StandIn` type allows)",
    note = "a prop of a type that is no `Option` is left out by `None` when the type has a value a plain read gives meanwhile: `impl tarve::StandIn for {Self} {{ fn stand_in() -> Self {{ .. }} }}` (`#[derive(Prop)]` writes one from `Default`)"
)]
pub trait StandIn {
    fn stand_in() -> Self;
}

macro_rules! stand_in_default {
    ($($type:ty)*) => {$(
        impl StandIn for $type {
            fn stand_in() -> Self {
                Self::default()
            }
        }
    )*};
}

stand_in_default!(bool char i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize f32 f64 String Cow<'static, str> Value Style);

/// What compiles as no value: the key's fallback.
impl StandIn for StyleValue {
    fn stand_in() -> Self {
        StyleValue::Null
    }
}

impl<T> StandIn for Vec<T> {
    fn stand_in() -> Self {
        Vec::new()
    }
}

impl<T: StandIn> StandIn for Rc<T> {
    fn stand_in() -> Self {
        Rc::new(T::stand_in())
    }
}

impl<T> IntoProp<Prop<Vec<T>>> for Vec<T> {
    fn into_prop(self) -> Prop<Vec<T>> {
        Prop::Static(self)
    }
}

/// An array literal (`items={[0, 1, 2]}`).
impl<T, const N: usize> IntoProp<Prop<Vec<T>>> for [T; N] {
    fn into_prop(self) -> Prop<Vec<T>> {
        Prop::Static(self.into())
    }
}

/// An array literal where a list is (`properties: ["opacity"]`), each item converted.
impl<T, U: IntoProp<T>, const N: usize> IntoProp<Vec<T>> for [U; N] {
    fn into_prop(self) -> Vec<T> {
        self.into_iter().map(IntoProp::into_prop).collect()
    }
}

impl<T> IntoProp<Prop<Option<T>>> for Option<T> {
    fn into_prop(self) -> Prop<Option<T>> {
        Prop::Static(self)
    }
}

macro_rules! lift_prop {
    ($($type:ty)*) => {$(
        impl IntoProp<Prop<$type>> for $type {
            fn into_prop(self) -> Prop<$type> {
                Prop::Static(self)
            }
        }
    )*};
}

lift_prop!(bool char i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize f32 f64 String Cow<'static, str> Value Style StyleValue);

/// `$from` taken where a `$to`, a `Prop<$to>` or an `Option<$to>` is, and returned by a closure
/// for a `Prop<$to>`.
macro_rules! convert_prop {
    ($($from:ty => $to:ty, |$value:ident| $convert:expr;)*) => {$(
        impl IntoPropValue<$to> for $from {
            fn into_prop_value(self) -> $to {
                let $value = self;
                $convert
            }
        }
        impl IntoProp<$to> for $from {
            fn into_prop(self) -> $to {
                <Self as IntoPropValue<$to>>::into_prop_value(self)
            }
        }
        impl IntoProp<Prop<$to>> for $from {
            fn into_prop(self) -> Prop<$to> {
                Prop::Static(<Self as IntoPropValue<$to>>::into_prop_value(self))
            }
        }
        impl IntoProp<Option<$to>> for $from {
            fn into_prop(self) -> Option<$to> {
                Some(<Self as IntoPropValue<$to>>::into_prop_value(self))
            }
        }
    )*};
}

convert_prop! {
    &str => String, |value| value.to_string();
    &String => String, |value| value.clone();
    &'static str => Cow<'static, str>, |value| Cow::Borrowed(value);
    String => Cow<'static, str>, |value| Cow::Owned(value);
    i32 => f64, |value| f64::from(value);
    u32 => f64, |value| f64::from(value);
    f32 => f64, |value| f64::from(value);
    i64 => f64, |value| value as f64;
    usize => f64, |value| value as f64;
    i32 => Value, |value| Value::from(value);
    i64 => Value, |value| Value::from(value);
    u32 => Value, |value| Value::from(value);
    u64 => Value, |value| Value::from(value);
    usize => Value, |value| Value::from(value);
    f32 => Value, |value| integral(Value::from(value));
    f64 => Value, |value| integral(Value::from(value));
    bool => Value, |value| Value::from(value);
    &str => Value, |value| Value::from(value);
    String => Value, |value| Value::from(value);
    i32 => StyleValue, |value| StyleValue::from(value);
    f64 => StyleValue, |value| StyleValue::from(value);
    &str => StyleValue, |value| StyleValue::from(value);
    String => StyleValue, |value| StyleValue::from(value);
}

/// A whole number as a JSON integer (native reads counts and sizes as integers).
pub(crate) fn integral(value: Value) -> Value {
    match value.as_f64() {
        Some(number) if value.is_f64() && number.fract() == 0.0 && number.abs() < 9.0e15 => {
            Value::from(number as i64)
        }
        _ => value,
    }
}

/// A number as text, as a JSON document has it: a whole number below 9e15 without a fraction,
/// another by its shortest digits, `null` for NaN and the infinities.
#[derive(Clone, Copy)]
pub(crate) struct Number(f64);

impl std::fmt::Display for Number {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self(value) = *self;
        if value.fract() == 0.0 && value.abs() < 9.0e15 {
            write!(f, "{}", value as i64)
        } else if value.is_finite() {
            f.write_str(zmij::Buffer::new().format_finite(value))
        } else {
            f.write_str("null")
        }
    }
}

pub(crate) fn number(value: f64) -> Number {
    Number(value)
}

/// A component's or element's props, built by markup: `builder()`, the setters, then `Build`.
pub trait Props: Sized {
    type Builder;
    /// The builder made the element already (an intrinsic element or an element-backed
    /// component): no component frame is needed around it.
    #[doc(hidden)]
    const ELEMENT: bool = false;
    fn builder() -> Self::Builder;
}

/// A builder holding every required prop: it builds the props.
pub trait Build {
    type Output;
    fn build(self) -> Self::Output;
}

/// `key` on a function component (an element's builder has its own): its identity among the tags
/// written at the same place. When the region around it runs again, the component built with the
/// same key there keeps its signals and its elements' native nodes, wherever it moved (`rerun`).
/// `#[component]` and `#[derive(Props)]` implement it for their builder in every state, and a
/// hand-written builder implements it unless it has a `key` of its own.
#[doc(hidden)]
pub trait Keyed: Sized {
    fn key<K: std::hash::Hash>(self, key: K) -> Self {
        crate::rerun::key(crate::keyed::hash(&key));
        self
    }
}

impl Keyed for NoPropsBuilder {}

/// The props of a component that takes none.
pub struct NoProps;

/// The builder of `NoProps`.
pub struct NoPropsBuilder;

impl Props for NoProps {
    type Builder = NoPropsBuilder;
    fn builder() -> NoPropsBuilder {
        NoPropsBuilder
    }
}

impl Build for NoPropsBuilder {
    type Output = NoProps;
    fn build(self) -> NoProps {
        NoProps
    }
}

/// What a tag names: a function of no props or of one props value, returning a view. `M` tells
/// the two shapes apart.
pub trait Component<M> {
    type Props: Props;
    fn render(self, props: Self::Props) -> Node;
}

#[doc(hidden)]
pub struct WithoutProps;
#[doc(hidden)]
pub struct WithProps<P>(PhantomData<P>);

impl<F: FnOnce() -> V, V: View> Component<WithoutProps> for F {
    type Props = NoProps;
    fn render(self, _: NoProps) -> Node {
        self().into_node()
    }
}

impl<F: FnOnce(P) -> V, P: Props, V: View> Component<WithProps<P>> for F {
    type Props = P;
    fn render(self, props: P) -> Node {
        self(props).into_node()
    }
}

/// Builds `component` with the props `set` gives its builder: what `create!` expands to. A
/// component runs once, untracked (reading a signal in its body makes no dependency). Built while
/// a region runs, it is told apart by where its tag is written (`rerun`): when the region runs
/// again, the component built at the same place keeps its signals, and its elements take over the
/// native nodes of the ones it built.
#[track_caller]
pub fn create<C, M, B>(component: C, set: impl FnOnce(<C::Props as Props>::Builder) -> B) -> Node
where
    C: Component<M>,
    B: Build<Output = C::Props>,
{
    let frame = crate::rerun::enter(std::panic::Location::caller());
    let props = set(<C::Props as Props>::builder()).build();
    let mut parts = Some((component, props));
    let mut render = move || {
        let (component, props) = parts.take().expect("rendered once");
        component.render(props)
    };
    if <C::Props as Props>::ELEMENT {
        element_node(frame, &mut render)
    } else {
        component_node(frame, &mut render)
    }
}

// Each tag is its own instance of `create`, inlined where it is written: what does not depend on
// the tag's types stays in these, once for all of them.

/// An element's tag, rendered: takes over the frame's identity when a region runs again.
#[inline(never)]
fn element_node(frame: Option<crate::rerun::Built>, render: &mut dyn FnMut() -> Node) -> Node {
    let Some(frame) = frame else {
        return render();
    };
    frame.own(0);
    crate::rerun::inherit();
    let node = render();
    crate::rerun::identify(node.keys(), frame.ident());
    node
}

/// A component's tag, rendered once, untracked, its panic going on after the component's frame
/// ends.
#[inline(never)]
fn component_node(frame: Option<crate::rerun::Built>, render: &mut dyn FnMut() -> Node) -> Node {
    enter_component();
    if let Some(frame) = &frame {
        frame.own(crate::reactive::depth());
    }
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        untrack(|| crate::elements::attrs::within_none(&mut *render))
    }));
    exit_component();
    match built {
        Ok(node) => node,
        Err(error) => std::panic::resume_unwind(error),
    }
}

/// `create` from a `create!` call: the elements one call site makes share what they compile to
/// (`compile::site`), the site named by where it is and `place`, where its tag is written.
#[track_caller]
#[inline]
pub fn create_at<C, M, B>(
    component: C,
    set: impl FnOnce(<C::Props as Props>::Builder) -> B,
    place: u64,
) -> Node
where
    C: Component<M>,
    B: Build<Output = C::Props>,
{
    if <C::Props as Props>::ELEMENT {
        crate::compile::site::next(std::panic::Location::caller(), place);
    }
    create(component, set)
}

/// A component's children, built when it chooses, once: `{children}` in its markup builds them
/// where it stands, as `children.build()` does.
///
/// ```no_run
/// # #![allow(non_snake_case)]
/// use tarve::prelude::*;
///
/// #[component]
/// fn Panel(title: String, children: Children) -> impl View {
///     view! { <Column><Text>{title}</Text>{children}</Column> }
/// }
///
/// fn App() -> impl View {
///     view! { <Panel title="Hello"><Text>"body"</Text></Panel> }
/// }
/// # fn main() { tarve::run(App) }
/// ```
pub struct Children(Box<dyn FnOnce() -> Node>);

impl Children {
    pub fn new<V: View>(build: impl FnOnce() -> V + 'static) -> Self {
        // Written inside a Field, they stay its written children wherever they are built.
        match crate::elements::attrs::form_disabled() {
            None => Self(Box::new(move || build().into_node())),
            Some(scope) => Self(Box::new(move || {
                crate::elements::attrs::within(Some(scope), || build().into_node())
            })),
        }
    }

    /// The children's nodes. Built while a region runs, the signals they make start fresh at each
    /// run, as the region's closure's do (`rerun`).
    pub fn build(self) -> Node {
        crate::rerun::children(|| untrack(self.0))
    }
}

/// `{children}` in markup: built where it is written, as `children.build()`.
impl View for Children {
    fn into_node(self) -> Node {
        self.build()
    }
}

impl<F: FnOnce() -> V + 'static, V: View> IntoProp<Children> for F {
    fn into_prop(self) -> Children {
        Children::new(self)
    }
}

/// Markup children of a component whose `children` are optional (`children: Option<Children>`).
impl<F: FnOnce() -> V + 'static, V: View> IntoProp<Option<Children>> for F {
    fn into_prop(self) -> Option<Children> {
        Some(Children::new(self))
    }
}

/// Markup written as the value of a `Node` prop (`icon={<Icon name="x" />}`): built here.
impl<F: FnOnce() -> Node> IntoProp<Node> for Markup<F> {
    fn into_prop(self) -> Node {
        (self.0)()
    }
}

impl<F: FnOnce() -> Node> IntoProp<Option<Node>> for Markup<F> {
    fn into_prop(self) -> Option<Node> {
        Some((self.0)())
    }
}

/// Markup written as the value of a `Children` prop: built when the component builds them.
impl<F: FnOnce() -> Node + 'static> IntoProp<Children> for Markup<F> {
    fn into_prop(self) -> Children {
        Children::new(self.0)
    }
}

impl<F: FnOnce() -> Node + 'static> IntoProp<Option<Children>> for Markup<F> {
    fn into_prop(self) -> Option<Children> {
        Some(Children::new(self.0))
    }
}

/// Children a component builds again each time it shows them (`Show`'s).
#[derive(Clone)]
pub struct ChildrenFn(Rc<dyn Fn() -> Node>);

impl ChildrenFn {
    pub fn new<V: View>(build: impl Fn() -> V + 'static) -> Self {
        match crate::elements::attrs::form_disabled() {
            None => Self(Rc::new(move || build().into_node())),
            Some(scope) => Self(Rc::new(move || {
                crate::elements::attrs::within(Some(scope.clone()), || build().into_node())
            })),
        }
    }

    pub fn build(&self) -> Node {
        untrack(|| (self.0)())
    }
}

impl<F: Fn() -> V + 'static, V: View> IntoProp<ChildrenFn> for F {
    fn into_prop(self) -> ChildrenFn {
        ChildrenFn::new(self)
    }
}

/// Markup written as the value of a `ChildrenFn` prop: built again each time it is shown.
impl<F: Fn() -> Node + 'static> IntoProp<ChildrenFn> for Markup<F> {
    fn into_prop(self) -> ChildrenFn {
        ChildrenFn::new(self.0)
    }
}

/// A component's handler prop (`onSelect`): called with the event's value.
pub struct Callback<A: 'static>(Rc<dyn Fn(A)>);

impl<A> Clone for Callback<A> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<A> Callback<A> {
    pub fn new(f: impl Fn(A) + 'static) -> Self {
        Self(Rc::new(f))
    }

    pub fn call(&self, value: A) {
        (self.0)(value);
    }
}

impl<A, F: Fn(A) + 'static> IntoProp<Callback<A>> for F {
    fn into_prop(self) -> Callback<A> {
        Callback::new(self)
    }
}
