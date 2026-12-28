//! A stand-in for `tarve::__private` and `tarve::elements`, enough for expansions to compile and
//! run without the `tarve` crate. Integration tests include it as a module, name themselves
//! `tarve` (`extern crate self as tarve;`) and re-export these two modules at their root; the
//! compile-fail tests build it as a crate of its own named `tarve`.

#![allow(dead_code, non_snake_case, unused_macros, unused_imports)]

use std::cell::Cell;
use std::fmt::{self, Display};
use std::rc::Rc;
pub use tarve_style::Style;

pub type Handler = Rc<dyn Fn(Event)>;

#[derive(Clone, Copy, Debug)]
pub struct Event;

pub enum Node {
    Element {
        tag: String,
        attrs: Vec<(String, String)>,
        /// The final style: `style` with `class`/`className` merged under it.
        style: Option<Style>,
        handlers: Vec<(String, Handler)>,
        children: Vec<Node>,
    },
    Text(String),
    List(Vec<Node>),
}

impl Node {
    pub fn element(tag: &str, attrs: Vec<(String, String)>, children: Vec<Node>) -> Node {
        Node::Element {
            tag: tag.trim_start_matches("r#").to_owned(),
            attrs,
            style: None,
            handlers: Vec::new(),
            children,
        }
    }

    /// The style of this element, or of the first element below it with one.
    pub fn style(&self) -> Option<&Style> {
        match self {
            Node::Element {
                style: Some(style), ..
            } => Some(style),
            Node::Element { children, .. } | Node::List(children) => {
                children.iter().find_map(Node::style)
            }
            _ => None,
        }
    }

    /// HTML-like text; lists flatten.
    pub fn render(&self) -> String {
        let mut out = String::new();
        self.render_into(&mut out);
        out
    }

    fn render_into(&self, out: &mut String) {
        match self {
            Node::Element {
                tag,
                attrs,
                children,
                ..
            } => {
                out.push('<');
                out.push_str(tag);
                for (k, v) in attrs {
                    out.push_str(&format!(" {k}=\"{v}\""));
                }
                out.push('>');
                for c in children {
                    c.render_into(out);
                }
                out.push_str(&format!("</{tag}>"));
            }
            Node::Text(t) => out.push_str(t),
            Node::List(list) => list.iter().for_each(|n| n.render_into(out)),
        }
    }

    /// Calls the first `name` handler found, depth first.
    pub fn fire(&self, name: &str) -> bool {
        match self {
            Node::Element {
                handlers, children, ..
            } => {
                if let Some((_, h)) = handlers.iter().find(|(n, _)| n == name) {
                    h(Event);
                    return true;
                }
                children.iter().any(|c| c.fire(name))
            }
            Node::Text(_) => false,
            Node::List(list) => list.iter().any(|c| c.fire(name)),
        }
    }
}

/// A copyable cell, like a signal.
pub struct Signal<T: 'static>(&'static Cell<T>);

impl<T> Clone for Signal<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Signal<T> {}

impl<T: Copy> Signal<T> {
    pub fn new(value: T) -> Self {
        Signal(Box::leak(Box::new(Cell::new(value))))
    }

    pub fn get(&self) -> T {
        self.0.get()
    }

    pub fn update(&self, f: impl FnOnce(&mut T)) {
        let mut v = self.0.get();
        f(&mut v);
        self.0.set(v);
    }
}

pub struct Children(Box<dyn FnOnce() -> Node>);

impl Children {
    pub fn render(self) -> Node {
        (self.0)()
    }
}

/// A children function taking an item, for `{|item| ...}` children.
pub struct Each<T>(Box<dyn Fn(T) -> Node>);

impl<T> Each<T> {
    pub fn call(&self, item: T) -> Node {
        (self.0)(item)
    }
}

#[derive(Clone)]
pub struct Callback(pub Handler);

/// A prop value: plain, or read again from a closure.
pub enum Prop<T> {
    Static(T),
    Dynamic(Box<dyn Fn() -> T>),
}

impl<T: Clone> Prop<T> {
    pub fn get(&self) -> T {
        match self {
            Prop::Static(value) => value.clone(),
            Prop::Dynamic(read) => read(),
        }
    }
}

impl<T: Clone + 'static> Prop<T> {
    /// As tarve's: `default` while not given or left out (here, a reactive value reading `None`
    /// is told by `LEFT_OUT`).
    pub fn given_or(prop: Option<Self>, default: T) -> Self {
        match prop {
            Some(Prop::Static(value)) => Prop::Static(value),
            Some(Prop::Dynamic(read)) => Prop::Dynamic(Box::new(move || {
                let value = read();
                if LEFT_OUT.with(|left_out| left_out.replace(false)) {
                    default.clone()
                } else {
                    value
                }
            })),
            None => Prop::Static(default),
        }
    }
}

thread_local! {
    /// A reactive `Option` read `None` (tarve's `Prop::maybe`).
    static LEFT_OUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// An options type written by hand as `#[derive(Options)]` writes it: `Default` from the field
/// defaults, a setter per field, `spread`, `FromOptions`, a `Member` per field and the plain
/// `Prop` value.
macro_rules! options {
    ($name:ident { $($field:ident: $ty:ty = $default:expr,)* }) => {
        #[derive(Clone, Debug, PartialEq)]
        pub struct $name {
            $(pub $field: $ty,)*
        }

        impl Default for $name {
            fn default() -> Self {
                $name { $($field: $default,)* }
            }
        }

        impl $name {
            $(
                pub fn $field(mut self, value: impl __private::IntoProp<$ty>) -> Self {
                    self.$field = __private::IntoProp::into_prop(value);
                    self
                }
            )*

            pub fn spread(self, base: Self) -> Self {
                base
            }
        }

        impl __private::FromOptions for $name {
            type Options = Self;
            fn from_options(options: Self) -> Self {
                options
            }
        }

        $(
            impl __private::Member<{ __private::key(stringify!($field)) }> for $name {
                type Value = $ty;
                type Output = Self;
                fn member(mut self, value: $ty) -> Self {
                    self.$field = value;
                    self
                }
            }
        )*

        impl __private::IntoProp<Prop<$name>> for $name {
            fn into_prop(self) -> Prop<$name> {
                Prop::Static(self)
            }
        }
    };
}

options!(Size {
    w: i32 = 0,
    h: i32 = 0,
});
options!(GlassOptions {
    tint: String = String::new(),
    blur: f64 = 8.0,
    size: Option<Size> = None,
});

pub mod __private {
    pub use super::{Callback, Children, Each, Node, Prop, Style};
    use super::{Event, Handler};
    pub use tarve_style;

    /// A key written in `style!`: `_2xl` is `2xl`, `r#type` is `type` (as tarve's `style_key`).
    pub const fn style_key(name: &str) -> Option<tarve_style::AnyKey> {
        let name = match name.as_bytes() {
            [b'r', b'#', ..] => name.split_at(2).1,
            [b'_', digit, ..] if digit.is_ascii_digit() => name.split_at(1).1,
            _ => name,
        };
        tarve_style::AnyKey::lookup(name)
    }

    pub trait IntoProp<T> {
        fn into_prop(self) -> T;

        /// A fixed `None` that leaves the prop out, as tarve's.
        fn is_left_out(&self) -> bool {
            false
        }
    }

    /// What a plain read of a prop left out gives, as tarve's.
    pub trait StandIn {
        fn stand_in() -> Self;
    }

    impl StandIn for i32 {
        fn stand_in() -> Self {
            0
        }
    }

    impl StandIn for String {
        fn stand_in() -> Self {
            String::new()
        }
    }

    /// `None` leaves the prop out, as tarve's.
    impl<T: StandIn + 'static> IntoProp<Prop<T>> for Option<T> {
        fn into_prop(self) -> Prop<T> {
            match self {
                Some(value) => Prop::Static(value),
                None => Prop::Dynamic(Box::new(|| {
                    super::LEFT_OUT.with(|left_out| left_out.set(true));
                    T::stand_in()
                })),
            }
        }

        fn is_left_out(&self) -> bool {
            self.is_none()
        }
    }

    /// A closure giving an `Option`: left out while `None`, as tarve's.
    pub struct Maybe<F>(pub F);

    impl<T: StandIn + 'static, F: Fn() -> Option<T> + 'static> IntoProp<Prop<T>> for Maybe<F> {
        fn into_prop(self) -> Prop<T> {
            Prop::Dynamic(Box::new(move || {
                (self.0)().unwrap_or_else(|| {
                    super::LEFT_OUT.with(|left_out| left_out.set(true));
                    T::stand_in()
                })
            }))
        }
    }

    impl<T> IntoProp<T> for T {
        fn into_prop(self) -> T {
            self
        }
    }

    impl IntoProp<String> for &str {
        fn into_prop(self) -> String {
            self.to_owned()
        }
    }

    impl<T> IntoProp<Option<T>> for T {
        fn into_prop(self) -> Option<T> {
            Some(self)
        }
    }

    impl<T, F: Fn() -> T + 'static> IntoProp<Prop<T>> for F {
        fn into_prop(self) -> Prop<T> {
            Prop::Dynamic(Box::new(self))
        }
    }

    impl<F: Fn(Event) + 'static> IntoProp<Callback> for F {
        fn into_prop(self) -> Callback {
            Callback(std::rc::Rc::new(self) as Handler)
        }
    }

    impl<F: FnOnce() -> V + 'static, V: IntoNode> IntoProp<Children> for F {
        fn into_prop(self) -> Children {
            super::Children(Box::new(move || self().into_node()))
        }
    }

    impl<T, F: Fn(T) -> V + 'static, V: IntoNode> IntoProp<Each<T>> for F {
        fn into_prop(self) -> Each<T> {
            super::Each(Box::new(move |item| self(item).into_node()))
        }
    }

    pub trait Props: Sized {
        type Builder;
        fn builder() -> Self::Builder;
    }

    pub trait Build {
        type Output;
        fn build(self) -> Self::Output;
    }

    pub struct NoProps;

    impl Build for NoProps {
        type Output = ();
        fn build(self) {}
    }

    /// A component or element function: `fn() -> V` or `fn(P) -> V` with `P: Props`.
    pub trait Component<P> {
        type Builder;
        type View;
        fn builder() -> Self::Builder;
        fn call(self, props: P) -> Self::View;
    }

    impl<F: FnOnce() -> V, V> Component<()> for F {
        type Builder = NoProps;
        type View = V;
        fn builder() -> NoProps {
            NoProps
        }
        fn call(self, _: ()) -> V {
            self()
        }
    }

    impl<F: FnOnce(P) -> V, P: Props, V> Component<P> for F {
        type Builder = P::Builder;
        type View = V;
        fn builder() -> P::Builder {
            P::builder()
        }
        fn call(self, props: P) -> V {
            self(props)
        }
    }

    pub fn mount<C: Component<P>, P, B: Build<Output = P>>(
        c: C,
        f: impl FnOnce(C::Builder) -> B,
    ) -> C::View {
        c.call(f(C::builder()).build())
    }

    /// As tarve's `create_at`: `mount`, the call site named by where it is and `place`.
    #[track_caller]
    pub fn mount_at<C: Component<P>, P, B: Build<Output = P>>(
        c: C,
        f: impl FnOnce(C::Builder) -> B,
        place: u64,
    ) -> C::View {
        std::hint::black_box((std::panic::Location::caller(), place));
        mount(c, f)
    }

    #[macro_export]
    macro_rules! __tarve_create {
        ($c:expr, $f:expr, $place:literal) => {
            $crate::__private::mount_at($c, $f, $place)
        };
        ($c:expr, $f:expr) => {
            $crate::__private::mount_at($c, $f, 0)
        };
    }
    pub use crate::__tarve_create as create;

    pub trait IntoNode {
        fn into_node(self) -> Node;
    }

    impl IntoNode for Node {
        fn into_node(self) -> Node {
            self
        }
    }

    macro_rules! display_nodes {
        ($($t:ty)*) => {$(
            impl IntoNode for $t {
                fn into_node(self) -> Node {
                    Node::Text(self.to_string())
                }
            }
        )*};
    }
    display_nodes!(String &str &String u8 i32 i64 u32 u64 usize f64 char bool);

    impl<T: IntoNode> IntoNode for Option<T> {
        fn into_node(self) -> Node {
            self.map_or(Node::List(Vec::new()), IntoNode::into_node)
        }
    }

    impl<T: IntoNode> IntoNode for Vec<T> {
        fn into_node(self) -> Node {
            Node::List(self.into_iter().map(IntoNode::into_node).collect())
        }
    }

    impl<F: Fn() -> T, T: IntoNode> IntoNode for F {
        fn into_node(self) -> Node {
            self().into_node()
        }
    }

    /// Markup written as a prop's value, as tarve's `Markup`: built where it is placed.
    pub struct Markup<F>(pub F);

    impl<F: FnOnce() -> Node> IntoNode for Markup<F> {
        fn into_node(self) -> Node {
            (self.0)()
        }
    }

    impl<F: FnOnce() -> Node> IntoProp<Node> for Markup<F> {
        fn into_prop(self) -> Node {
            (self.0)()
        }
    }

    /// The arms of a child ternary of two types, as tarve's `Either`.
    pub enum Either<A, B> {
        A(A),
        B(B),
    }

    impl<A: IntoNode, B: IntoNode> IntoNode for Either<A, B> {
        fn into_node(self) -> Node {
            match self {
                Either::A(a) => a.into_node(),
                Either::B(b) => b.into_node(),
            }
        }
    }

    /// What builds a prop shown more than once, as tarve's `ChildrenFn`.
    impl<F: Fn() -> Node + 'static> IntoProp<Each<()>> for Markup<F> {
        fn into_prop(self) -> Each<()> {
            super::Each(Box::new(move |()| (self.0)()))
        }
    }

    macro_rules! tuple_nodes {
        ($(($($t:ident)*))*) => {$(
            impl<$($t: IntoNode),*> IntoNode for ($($t,)*) {
                #[allow(non_snake_case, clippy::unused_unit)]
                fn into_node(self) -> Node {
                    let ($($t,)*) = self;
                    Node::List(vec![$($t.into_node()),*])
                }
            }
        )*};
    }
    tuple_nodes!(() (A) (A B) (A B C) (A B C D) (A B C D E) (A B C D E F) (A B C D E F G)
        (A B C D E F G H) (A B C D E F G H I) (A B C D E F G H I J) (A B C D E F G H I J K)
        (A B C D E F G H I J K L));

    #[macro_export]
    macro_rules! __tarve_child {
        ($e:expr) => {
            $crate::__private::IntoNode::into_node($e)
        };
    }
    pub use crate::__tarve_child as child;

    #[macro_export]
    macro_rules! __tarve_text {
        ($s:literal) => {
            $crate::__private::Node::Text(::std::string::String::from($s))
        };
    }
    pub use crate::__tarve_text as text;

    /// A component's children written as one string, as tarve's.
    pub fn text_children(text: &'static str) -> impl Fn() -> Node + Copy + 'static {
        move || Node::Text(::std::string::String::from(text))
    }

    #[macro_export]
    macro_rules! __tarve_style {
        (@key $key:ident) => {{
            const KEY: $crate::__private::tarve_style::AnyKey =
                match $crate::__private::style_key(stringify!($key)) {
                    Some(key) => key,
                    None => panic!(concat!("unknown style key `", stringify!($key), "`")),
                };
            KEY
        }};
        (@entries $s:ident) => {};
        (@entries $s:ident .. $base:expr $(, $($rest:tt)*)?) => {
            $s = $s.overlay(&$base);
            $($crate::__private::style!(@entries $s $($rest)*);)?
        };
        (@entries $s:ident $key:ident : { $($inner:tt)* } $(, $($rest:tt)*)?) => {
            $s.set_any(
                $crate::__private::style!(@key $key),
                $crate::__private::tarve_style::StyleValue::Style($crate::__private::style!{ $($inner)* }),
            );
            $($crate::__private::style!(@entries $s $($rest)*);)?
        };
        (@entries $s:ident $key:ident : $value:expr $(, $($rest:tt)*)?) => {
            $s.set_any($crate::__private::style!(@key $key), $value);
            $($crate::__private::style!(@entries $s $($rest)*);)?
        };
        ($($t:tt)*) => {{
            #[allow(unused_mut)]
            let mut s = $crate::__private::Style::new();
            $crate::__private::style!(@entries s $($t)*);
            s
        }};
    }
    pub use crate::__tarve_style as style;

    /// A style key's object or array value, untyped (the run time types it for its key).
    #[macro_export]
    macro_rules! __tarve_style_value {
        ({ $($name:literal : $value:expr),* $(,)? }) => {
            $crate::__private::tarve_style::StyleValue::object([
                $(($name, $crate::__private::tarve_style::StyleValue::from($value)),)*
            ])
        };
        ([ $($value:expr),* $(,)? ]) => {
            $crate::__private::tarve_style::StyleValue::List(
                ::std::vec![$($crate::__private::tarve_style::StyleValue::from($value),)*].into(),
            )
        };
    }
    pub use crate::__tarve_style_value as style_value;

    /// The number an object literal names a prop or an options field by: FNV-1a of its name.
    pub const fn key(name: &str) -> u64 {
        let bytes = name.as_bytes();
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut i = 0;
        while i < bytes.len() {
            hash = (hash ^ bytes[i] as u64).wrapping_mul(0x0000_0100_0000_01b3);
            i += 1;
        }
        hash
    }

    /// The prop or options field named `K` (`key("glass")`): the type it holds and the setter.
    /// `#[component]`, `#[derive(Props)]` and `#[derive(Options)]` implement it for every field,
    /// with no bound, so a field of any type costs nothing until an object literal sets it.
    #[diagnostic::on_unimplemented(
        message = "`{Self}` has no prop or field of this name",
        label = "no such prop or field"
    )]
    pub trait Member<const K: u64>: Sized {
        type Value;
        type Output;
        fn member(self, value: Self::Value) -> Self::Output;
    }

    /// A type an object literal writes: built from its options value (`#[derive(Options)]`).
    #[diagnostic::on_unimplemented(
        message = "`{Self}` can't be written as an object literal",
        label = "this takes `{Self}`, not an options type",
        note = "`#[derive(Options)]` makes a struct of options writable as `{{ field: value }}`"
    )]
    pub trait FromOptions: Sized {
        type Options: Default;
        fn from_options(options: Self::Options) -> Self;
        const STYLE: bool = false;
        fn from_style(style: StyleArg) -> Self {
            let _ = style;
            unreachable!("`view!` gives a style to a style type only")
        }
    }

    impl<T: FromOptions> FromOptions for Option<T> {
        type Options = T::Options;
        fn from_options(options: T::Options) -> Self {
            Some(T::from_options(options))
        }
        const STYLE: bool = T::STYLE;
        fn from_style(style: StyleArg) -> Self {
            Some(T::from_style(style))
        }
    }

    impl<T: FromOptions> FromOptions for Prop<T> {
        type Options = T::Options;
        fn from_options(options: T::Options) -> Self {
            Prop::Static(T::from_options(options))
        }
        const STYLE: bool = T::STYLE;
        fn from_style(style: StyleArg) -> Self {
            Prop::Static(T::from_style(style))
        }
    }

    /// A type an array holding object literals writes.
    #[diagnostic::on_unimplemented(
        message = "`{Self}` can't be written as an array of object literals",
        label = "this takes `{Self}`, not a list of an options type"
    )]
    pub trait FromList: Sized {
        type List: Default;
        fn from_list(list: Self::List) -> Self;
    }

    impl<T: FromOptions> FromList for Vec<T> {
        type List = ObjectList<T>;
        fn from_list(list: ObjectList<T>) -> Self {
            list.0
        }
    }

    impl<T: FromList> FromList for Option<T> {
        type List = T::List;
        fn from_list(list: T::List) -> Self {
            Some(T::from_list(list))
        }
    }

    impl<T: FromList> FromList for Prop<T> {
        type List = T::List;
        fn from_list(list: T::List) -> Self {
            Prop::Static(T::from_list(list))
        }
    }

    /// The items of an array holding object literals, in order.
    pub struct ObjectList<T>(Vec<T>);

    impl<T> Default for ObjectList<T> {
        fn default() -> Self {
            ObjectList(Vec::new())
        }
    }

    impl<T: FromOptions> ObjectList<T> {
        /// An object literal item.
        pub fn item<F: FnOnce(T::Options) -> T::Options>(mut self, f: F) -> Self {
            const {
                assert!(
                    !T::STYLE,
                    "an object literal that is not a style, where a style goes"
                )
            };
            self.0.push(T::from_options(f(Default::default())));
            self
        }

        /// An app's object literal item that is a style.
        pub fn __item_or_style<F: FnOnce(Arm<T::Options>) -> Built<T::Options>>(
            mut self,
            f: F,
        ) -> Self {
            let arm = if T::STYLE {
                Arm::Style
            } else {
                Arm::Options(Default::default())
            };
            self.0.push(match f(arm) {
                Built::Style(style) => T::from_style(style),
                Built::Options(options) => T::from_options(options),
            });
            self
        }

        /// Any other item.
        pub fn value(mut self, item: impl Into<T>) -> Self {
            self.0.push(item.into());
            self
        }

        /// `...items`.
        pub fn extend(mut self, items: impl IntoIterator<Item = T>) -> Self {
            self.0.extend(items);
            self
        }
    }

    /// A prop or options field an object literal sets.
    #[diagnostic::on_unimplemented(
        message = "`{Self}` has no prop or field of this name taking an object literal",
        label = "no such prop or field"
    )]
    pub trait ObjectProp<const K: u64>: Sized {
        type Options: Default;
        type Output;
        const STYLE: bool = false;
        fn set_object(self, options: Self::Options) -> Self::Output;
        fn set_named(self, name: &'static str, options: Self::Options) -> Self::Output {
            let _ = name;
            self.set_object(options)
        }
        fn set_style(self, name: &'static str, style: StyleArg) -> Self::Output {
            let _ = (name, style);
            unreachable!("`view!` gives a style to a style type only")
        }
    }

    impl<B: Member<K>, const K: u64> ObjectProp<K> for B
    where
        B::Value: FromOptions,
    {
        type Options = <B::Value as FromOptions>::Options;
        type Output = B::Output;
        const STYLE: bool = <B::Value as FromOptions>::STYLE;
        fn set_object(self, options: Self::Options) -> Self::Output {
            self.member(FromOptions::from_options(options))
        }
        fn set_style(self, _: &'static str, style: StyleArg) -> Self::Output {
            self.member(FromOptions::from_style(style))
        }
    }

    /// A prop or options field an array holding object literals sets.
    #[diagnostic::on_unimplemented(
        message = "`{Self}` has no prop or field of this name taking an array of object literals",
        label = "no such prop or field"
    )]
    pub trait ListProp<const K: u64>: Sized {
        type List: Default;
        type Output;
        fn set_list(self, list: Self::List) -> Self::Output;
        fn set_list_named(self, name: &'static str, list: Self::List) -> Self::Output {
            let _ = name;
            self.set_list(list)
        }
    }

    impl<B: Member<K>, const K: u64> ListProp<K> for B
    where
        B::Value: FromList,
    {
        type List = <B::Value as FromList>::List;
        type Output = B::Output;
        fn set_list(self, list: Self::List) -> Self::Output {
            self.member(FromList::from_list(list))
        }
    }

    /// What `view!` calls for an object literal (`glass={{ tint: "red" }}` is
    /// `p.__object::<{ key("glass") }, _>(move |o| o.tint("red"))`) or an array holding some
    /// (`p.__list::<{ key("items") }, _>(move |l| l.item(..).value(..).extend(..))`): the prop's
    /// type gives the closure's parameter its type, so each member is a typed setter call.
    pub trait ObjectExt: Sized {
        fn __object<const K: u64, F>(self, f: F) -> <Self as ObjectProp<K>>::Output
        where
            Self: ObjectProp<K>,
            F: FnOnce(<Self as ObjectProp<K>>::Options) -> <Self as ObjectProp<K>>::Options,
        {
            const {
                assert!(
                    !<Self as ObjectProp<K>>::STYLE,
                    "an object literal that is not a style, where a style goes"
                )
            };
            let options = f(Default::default());
            self.set_object(options)
        }

        fn __list<const K: u64, F>(self, f: F) -> <Self as ListProp<K>>::Output
        where
            Self: ListProp<K>,
            F: FnOnce(<Self as ListProp<K>>::List) -> <Self as ListProp<K>>::List,
        {
            let list = f(Default::default());
            self.set_list(list)
        }

        /// A map's object literal (`uniforms={{ time: 1 }}`, `view!`'s `MAP_PROPS`).
        fn __map<const K: u64, F>(self, f: F) -> <Self as MapProp<K>>::Output
        where
            Self: MapProp<K>,
            F: FnOnce(<Self as MapProp<K>>::Map) -> <Self as MapProp<K>>::Map,
        {
            let map = f(Default::default());
            self.set_map(map)
        }

        fn __member_object<const K: u64, F>(
            self,
            name: &'static str,
            f: F,
        ) -> <Self as ObjectProp<K>>::Output
        where
            Self: ObjectProp<K>,
            F: FnOnce(<Self as ObjectProp<K>>::Options) -> <Self as ObjectProp<K>>::Options,
        {
            const {
                assert!(
                    !<Self as ObjectProp<K>>::STYLE,
                    "an object literal that is not a style, where a style goes"
                )
            };
            let options = f(Default::default());
            self.set_named(name, options)
        }

        fn __member_list<const K: u64, F>(
            self,
            name: &'static str,
            f: F,
        ) -> <Self as ListProp<K>>::Output
        where
            Self: ListProp<K>,
            F: FnOnce(<Self as ListProp<K>>::List) -> <Self as ListProp<K>>::List,
        {
            let list = f(Default::default());
            self.set_list_named(name, list)
        }

        fn __style_or_object<const K: u64, F>(
            self,
            name: &'static str,
            f: F,
        ) -> <Self as ObjectProp<K>>::Output
        where
            Self: ObjectProp<K>,
            F: FnOnce(
                Arm<<Self as ObjectProp<K>>::Options>,
            ) -> Built<<Self as ObjectProp<K>>::Options>,
        {
            if <Self as ObjectProp<K>>::STYLE {
                match f(Arm::Style) {
                    Built::Style(style) => self.set_style(name, style),
                    Built::Options(_) => unreachable!(),
                }
            } else {
                match f(Arm::Options(Default::default())) {
                    Built::Options(options) => self.set_named(name, options),
                    Built::Style(_) => unreachable!(),
                }
            }
        }

        /// A literal outside a closed union on a tag of a tarve component's name, as tarve's.
        fn __refuse<F: FnOnce(&Self)>(self, check: F) -> Self {
            let _ = check;
            self
        }
    }

    impl<T> ObjectExt for T {}

    /// A builder of tarve's own, as tarve's.
    pub trait BuiltIn {}

    pub struct Refuse<'a, B>(pub &'a B);
    pub struct Accepted;
    pub struct Refused;

    pub trait RefuseBuiltIn {
        fn verdict(&self) -> Refused {
            Refused
        }
    }

    impl<B: BuiltIn> RefuseBuiltIn for Refuse<'_, B> {}

    pub trait RefuseApp {
        fn verdict(&self) -> Accepted {
            Accepted
        }
    }

    impl<B> RefuseApp for &Refuse<'_, B> {}

    const RENDER_ITEM: u64 = key("renderItem");

    /// `renderItemAlone`/`renderItemUnread` on an app's component: its `renderItem`, as tarve's.
    #[allow(non_snake_case)]
    pub trait RenderItemMember: Sized {
        fn renderItemAlone<V>(self, render: V) -> <Self as Member<RENDER_ITEM>>::Output
        where
            Self: Member<RENDER_ITEM>,
            V: IntoProp<<Self as Member<RENDER_ITEM>>::Value>,
        {
            self.member(render.into_prop())
        }

        fn renderItemUnread<V>(self, render: V) -> <Self as Member<RENDER_ITEM>>::Output
        where
            Self: Member<RENDER_ITEM>,
            V: IntoProp<<Self as Member<RENDER_ITEM>>::Value>,
        {
            self.member(render.into_prop())
        }
    }

    impl<T> RenderItemMember for T {}

    /// `key` on a component: its identity, as tarve's.
    pub trait Keyed: Sized {
        fn key<K: core::hash::Hash>(self, _key: K) -> Self {
            self
        }
    }

    pub enum Arm<O> {
        Style,
        Options(O),
    }

    pub enum Built<O> {
        Style(StyleArg),
        Options(O),
    }

    /// A style literal's value (the stand-in's `style!` builds a whole `Style`).
    pub struct StyleArg(pub Style);

    impl From<Style> for StyleArg {
        fn from(style: Style) -> Self {
            StyleArg(style)
        }
    }

    /// A type a map's object literal writes: its entries by key, each value typed.
    #[diagnostic::on_unimplemented(
        message = "`{Self}` can't be written as a map's object literal",
        label = "this takes `{Self}`, not a map"
    )]
    pub trait FromMap: Sized {
        type Map: Default;
        fn from_map(map: Self::Map) -> Self;
    }

    impl<T> FromMap for Vec<(String, T)> {
        type Map = ObjectMap<T>;
        fn from_map(map: ObjectMap<T>) -> Self {
            map.0
        }
    }

    impl<T: FromMap> FromMap for Option<T> {
        type Map = T::Map;
        fn from_map(map: T::Map) -> Self {
            Some(T::from_map(map))
        }
    }

    impl<T: FromMap> FromMap for Prop<T> {
        type Map = T::Map;
        fn from_map(map: T::Map) -> Self {
            Prop::Static(T::from_map(map))
        }
    }

    /// The entries of a map's object literal, in order.
    pub struct ObjectMap<T>(Vec<(String, T)>);

    impl<T> Default for ObjectMap<T> {
        fn default() -> Self {
            ObjectMap(Vec::new())
        }
    }

    impl<T> ObjectMap<T> {
        pub fn __entry(mut self, key: &str, value: impl IntoProp<T>) -> Self {
            self.0.push((key.to_owned(), value.into_prop()));
            self
        }

        /// `...entries`.
        pub fn spread(mut self, entries: impl IntoIterator<Item = (String, T)>) -> Self {
            self.0.extend(entries);
            self
        }
    }

    impl<T: FromOptions> ObjectMap<T> {
        pub fn __entry_object<F: FnOnce(T::Options) -> T::Options>(
            mut self,
            key: &str,
            f: F,
        ) -> Self {
            self.0
                .push((key.to_owned(), T::from_options(f(Default::default()))));
            self
        }
    }

    impl<T: FromList> ObjectMap<T> {
        pub fn __entry_list<F: FnOnce(T::List) -> T::List>(mut self, key: &str, f: F) -> Self {
            self.0
                .push((key.to_owned(), T::from_list(f(Default::default()))));
            self
        }
    }

    /// An app's map prop (`Vec<(String, T)>`) is written as options are, its keys methods of the
    /// view's trait of map keys.
    impl<T> FromOptions for Vec<(String, T)> {
        type Options = ObjectMap<T>;
        fn from_options(map: ObjectMap<T>) -> Self {
            map.0
        }
    }

    pub trait MapEntries: Sized {
        type Value;
        fn map_entry<V: IntoProp<Self::Value>>(self, key: &'static str, value: V) -> Self;
    }

    impl<T> MapEntries for ObjectMap<T> {
        type Value = T;
        fn map_entry<V: IntoProp<T>>(self, key: &'static str, value: V) -> Self {
            self.__entry(key, value)
        }
    }

    impl<T: FromOptions, const K: u64> ObjectProp<K> for ObjectMap<T> {
        type Options = T::Options;
        type Output = Self;
        const STYLE: bool = T::STYLE;
        fn set_object(self, _: T::Options) -> Self {
            unreachable!("`view!` names a map's object values")
        }
        fn set_named(mut self, name: &'static str, options: T::Options) -> Self {
            self.0.push((name.to_owned(), T::from_options(options)));
            self
        }
        fn set_style(mut self, name: &'static str, style: StyleArg) -> Self {
            self.0.push((name.to_owned(), T::from_style(style)));
            self
        }
    }

    impl<T: FromList, const K: u64> ListProp<K> for ObjectMap<T> {
        type List = T::List;
        type Output = Self;
        fn set_list(self, _: T::List) -> Self {
            unreachable!("`view!` names a map's array values")
        }
        fn set_list_named(mut self, name: &'static str, list: T::List) -> Self {
            self.0.push((name.to_owned(), T::from_list(list)));
            self
        }
    }

    /// A style type's options: the setters beside a style only type-check, and do nothing.
    #[derive(Default)]
    pub struct StyleOptions;

    impl StyleOptions {
        pub fn spread<T>(self, _: T) -> Self {
            self
        }
        pub fn item<F: FnOnce(StyleOptions) -> StyleOptions>(self, _: F) -> Self {
            self
        }
        pub fn __item_or_style<F: FnOnce(Arm<StyleOptions>) -> Built<StyleOptions>>(
            self,
            _: F,
        ) -> Self {
            self
        }
        pub fn list<F: FnOnce(StyleOptions) -> StyleOptions>(self, _: F) -> Self {
            self
        }
        pub fn value<T>(self, _: T) -> Self {
            self
        }
        pub fn extend<T>(self, _: T) -> Self {
            self
        }
    }

    impl<const K: u64> ObjectProp<K> for StyleOptions {
        type Options = StyleOptions;
        type Output = Self;
        fn set_object(self, _: StyleOptions) -> Self {
            self
        }
    }

    impl<const K: u64> ListProp<K> for StyleOptions {
        type List = StyleOptions;
        type Output = Self;
        fn set_list(self, _: StyleOptions) -> Self {
            self
        }
    }

    pub trait StyleEntry<V, M>: Sized {
        fn style_entry(self, key: &'static str, value: V) -> Self;
    }

    impl<V> StyleEntry<V, ()> for StyleOptions {
        fn style_entry(self, _: &'static str, _: V) -> Self {
            self
        }
    }

    impl FromOptions for Style {
        type Options = StyleOptions;
        fn from_options(_: StyleOptions) -> Self {
            unreachable!("a style type takes a style")
        }
        const STYLE: bool = true;
        fn from_style(style: StyleArg) -> Self {
            style.0
        }
    }

    /// A prop or options field a map's object literal sets.
    #[diagnostic::on_unimplemented(
        message = "`{Self}` has no prop or field of this name taking a map",
        label = "no such prop or field"
    )]
    pub trait MapProp<const K: u64>: Sized {
        type Map: Default;
        type Output;
        fn set_map(self, map: Self::Map) -> Self::Output;
    }

    impl<B: Member<K>, const K: u64> MapProp<K> for B
    where
        B::Value: FromMap,
    {
        type Map = <B::Value as FromMap>::Map;
        type Output = B::Output;
        fn set_map(self, map: Self::Map) -> Self::Output {
            self.member(FromMap::from_map(map))
        }
    }

    /// A string literal `view!` gives a member naming a field of the row type (a `columns` item's
    /// `accessor`, or its `key` where no `value` gives the cell): `Field::<{ key("name") }>("name")`.
    pub struct Field<const K: u64>(pub &'static str);

    /// A column's `key` takes a field as its name.
    impl<const K: u64> IntoProp<String> for Field<K> {
        fn into_prop(self) -> String {
            self.0.to_owned()
        }
    }

    /// The row's field named `K`, as `tarve::record!` writes one per field.
    #[diagnostic::on_unimplemented(
        message = "`{Self}` has no field of this name",
        label = "not a field of `{Self}`"
    )]
    pub trait HasField<const K: u64> {
        type Value;
        fn get(&self) -> &Self::Value;
    }
}

/// Rows of sizes (`grid={[[{ w: 1 }], [{ h: 2 }, size]]}`): an array of arrays holding object
/// literals, as Svg's `nodes` is.
#[derive(Debug, PartialEq)]
pub struct Rows(pub Vec<Vec<Size>>);

#[derive(Default)]
pub struct RowList(Vec<Vec<Size>>);

impl RowList {
    pub fn list(
        mut self,
        f: impl FnOnce(__private::ObjectList<Size>) -> __private::ObjectList<Size>,
    ) -> Self {
        let row = f(Default::default());
        self.0
            .push(<Vec<Size> as __private::FromList>::from_list(row));
        self
    }

    pub fn value(mut self, row: Vec<Size>) -> Self {
        self.0.push(row);
        self
    }
}

impl __private::FromList for Rows {
    type List = RowList;
    fn from_list(list: RowList) -> Self {
        Rows(list.0)
    }
}

/// A row read by name at run time (`Record::field`), as `tarve::record!` writes it.
pub trait Record {
    fn field(&self, key: &str) -> String;
}

#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    pub name: String,
    pub age: u32,
}

impl Default for Person {
    fn default() -> Self {
        Person {
            name: "Ann".into(),
            age: 31,
        }
    }
}

impl Record for Person {
    fn field(&self, key: &str) -> String {
        match key {
            "name" => self.name.clone(),
            "age" => self.age.to_string(),
            _ => String::new(),
        }
    }
}

impl __private::HasField<{ __private::key("name") }> for Person {
    type Value = String;
    fn get(&self) -> &String {
        &self.name
    }
}

impl __private::HasField<{ __private::key("age") }> for Person {
    type Value = u32;
    fn get(&self) -> &u32 {
        &self.age
    }
}

/// A field read directly.
pub type Get<R> = fn(&R) -> String;

/// How a column reads a row: a field directly, a field named at run time, or a closure.
pub enum Read<R> {
    Field(Get<R>),
    Name(String),
    With(Rc<dyn Fn(&R) -> String>),
}

/// A field named at run time (`accessor: ByName(name)`): read by `Record::field`.
pub struct ByName(pub String);

pub struct Direct;
pub struct Closure;

/// What a Table column's `accessor` takes.
pub trait IntoAccessor<R, M> {
    fn into_read(self) -> Read<R>;
}

impl<R: __private::HasField<K>, const K: u64> IntoAccessor<R, Direct> for __private::Field<K>
where
    R::Value: Display,
{
    fn into_read(self) -> Read<R> {
        Read::Field(|row| row.get().to_string())
    }
}

impl<R> IntoAccessor<R, Direct> for ByName {
    fn into_read(self) -> Read<R> {
        Read::Name(self.0)
    }
}

impl<R, F: Fn(&R) -> String + 'static> IntoAccessor<R, Closure> for F {
    fn into_read(self) -> Read<R> {
        Read::With(Rc::new(self))
    }
}

/// What a DataGrid column's `key` takes: a field, read directly where no `value` is given, or
/// any column name.
pub trait IntoColumnKey<R> {
    fn into_key(self) -> (String, Option<Get<R>>);
}

impl<R: __private::HasField<K>, const K: u64> IntoColumnKey<R> for __private::Field<K>
where
    R::Value: Display,
{
    fn into_key(self) -> (String, Option<Get<R>>) {
        (self.0.to_owned(), Some(|row| row.get().to_string()))
    }
}

impl<R> IntoColumnKey<R> for &str {
    fn into_key(self) -> (String, Option<Get<R>>) {
        (self.to_owned(), None)
    }
}

impl<R> IntoColumnKey<R> for String {
    fn into_key(self) -> (String, Option<Get<R>>) {
        (self, None)
    }
}

/// A column, standing in for DataGrid's (`key`, `value`) and Table's (`key`, `accessor`).
pub struct Column<R: 'static> {
    pub key: String,
    pub header: String,
    pub read: Option<Read<R>>,
}

impl<R> Default for Column<R> {
    fn default() -> Self {
        Column {
            key: String::new(),
            header: String::new(),
            read: None,
        }
    }
}

impl<R: Record> Column<R> {
    pub fn header(mut self, header: impl __private::IntoProp<String>) -> Self {
        self.header = header.into_prop();
        self
    }

    pub fn value(mut self, value: impl Fn(&R) -> String + 'static) -> Self {
        self.read = Some(Read::With(Rc::new(value)));
        self
    }

    /// The cell: the column's read, else the field named `key` by name.
    pub fn cell(&self, row: &R) -> String {
        match &self.read {
            Some(Read::Field(get)) => get(row),
            Some(Read::Name(name)) => row.field(name),
            Some(Read::With(f)) => f(row),
            None => row.field(&self.key),
        }
    }
}

impl<R> __private::FromOptions for Column<R> {
    type Options = Self;
    fn from_options(options: Self) -> Self {
        options
    }
}

/// DataGrid's column (`key` checked when no `value` reads the cell).
pub struct GridColumn<R: 'static>(pub Column<R>);

impl<R> Default for GridColumn<R> {
    fn default() -> Self {
        GridColumn(Column::default())
    }
}

#[allow(non_snake_case)]
impl<R: Record> GridColumn<R> {
    pub fn key(mut self, key: impl IntoColumnKey<R>) -> Self {
        let (key, field) = key.into_key();
        self.0.key = key;
        if let (Some(get), None) = (field, &self.0.read) {
            self.0.read = Some(Read::Field(get));
        }
        self
    }

    pub fn header(self, header: impl __private::IntoProp<String>) -> Self {
        GridColumn(self.0.header(header))
    }

    pub fn value(self, value: impl Fn(&R) -> String + 'static) -> Self {
        GridColumn(self.0.value(value))
    }

    /// The cell's view (rendered as text here), which reads the row itself.
    pub fn render(self, render: impl Fn(&R) -> String + 'static) -> Self {
        GridColumn(self.0.value(render))
    }

    /// A sort by the column's value (its `key`'s field, where no `value` gives it).
    pub fn sortable(self, _: bool) -> Self {
        self
    }

    /// A search through the column's value.
    pub fn searchable(self, _: bool) -> Self {
        self
    }

    /// The sort's own order: it reads no value.
    pub fn compare(self, _: impl Fn(&R, &R) -> std::cmp::Ordering + 'static) -> Self {
        self
    }
}

impl<R> __private::FromOptions for GridColumn<R> {
    type Options = Self;
    fn from_options(options: Self) -> Self {
        options
    }
}

/// Table's column (`key` a name, `accessor` a field or closure).
impl<R: Record> Column<R> {
    pub fn key(mut self, key: impl __private::IntoProp<String>) -> Self {
        self.key = key.into_prop();
        self
    }

    pub fn accessor<M>(mut self, accessor: impl IntoAccessor<R, M>) -> Self {
        self.read = Some(accessor.into_read());
        self
    }
}

/// `<Grid<R> columns={[..]}/>` and `<Table<R> columns={[..]}/>`: the columns' cells of `rows`,
/// rendered as text.
pub struct GridProps<C> {
    pub columns: Vec<C>,
}

impl<C> __private::Props for GridProps<C> {
    type Builder = GridProps<C>;
    fn builder() -> Self {
        GridProps {
            columns: Vec::new(),
        }
    }
}

impl<C> __private::Build for GridProps<C> {
    type Output = Self;
    fn build(self) -> Self {
        self
    }
}

impl<C> __private::Member<{ __private::key("columns") }> for GridProps<C> {
    type Value = Vec<C>;
    type Output = Self;
    fn member(mut self, columns: Vec<C>) -> Self {
        self.columns = columns;
        self
    }
}

fn cells<R: Record>(columns: &[&Column<R>], rows: &[R]) -> Node {
    let text = rows
        .iter()
        .map(|row| {
            columns
                .iter()
                .map(|c| format!("{}={}", c.key, c.cell(row)))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("; ");
    Node::Text(text)
}

#[allow(non_snake_case)]
pub fn Grid<R: Record + Default>(props: GridProps<GridColumn<R>>) -> Node {
    let columns: Vec<&Column<R>> = props.columns.iter().map(|c| &c.0).collect();
    cells(&columns, &[R::default()])
}

#[allow(non_snake_case)]
pub fn Table<R: Record + Default>(props: GridProps<Column<R>>) -> Node {
    let columns: Vec<&Column<R>> = props.columns.iter().collect();
    cells(&columns, &[R::default()])
}

/// Components of tarve's, as the stand-in has them: an element's builder, which is tarve's
/// (`BuiltIn`).
pub fn Button(el: elements::El) -> Node {
    elements::button(el)
}

pub fn Text(el: elements::El) -> Node {
    elements::span(el)
}

/// A list of tarve's: a row of its item and index, or of its item alone (`<alone>`).
pub struct ListProps<T> {
    items: Vec<T>,
    render: Option<Box<dyn Fn(T, usize) -> Node>>,
    alone: bool,
}

impl<T> __private::Props for ListProps<T> {
    type Builder = Self;
    fn builder() -> Self {
        ListProps {
            items: Vec::new(),
            render: None,
            alone: false,
        }
    }
}

impl<T> __private::Build for ListProps<T> {
    type Output = Self;
    fn build(self) -> Self {
        self
    }
}

impl<T> __private::BuiltIn for ListProps<T> {}

impl<T: 'static> ListProps<T> {
    pub fn items(mut self, items: Vec<T>) -> Self {
        self.items = items;
        self
    }

    pub fn renderItem<V: __private::IntoNode>(
        mut self,
        render: impl Fn(T, usize) -> V + 'static,
    ) -> Self {
        self.render = Some(Box::new(move |item, index| render(item, index).into_node()));
        self.alone = false;
        self
    }

    pub fn renderItemAlone<V: __private::IntoNode>(
        mut self,
        render: impl Fn(T) -> V + 'static,
    ) -> Self {
        self.render = Some(Box::new(move |item, _| render(item).into_node()));
        self.alone = true;
        self
    }

    pub fn renderItemUnread<V: __private::IntoNode>(
        self,
        render: impl Fn(T, usize) -> V + 'static,
    ) -> Self {
        self.renderItemAlone(move |item| render(item, 0))
    }
}

pub fn List<T: 'static>(props: ListProps<T>) -> Node {
    let render = props.render.expect("renderItem");
    let rows = props
        .items
        .into_iter()
        .enumerate()
        .map(|(index, item)| render(item, index))
        .collect();
    Node::element(
        if props.alone { "alone" } else { "indexed" },
        Vec::new(),
        rows,
    )
}

pub mod elements {
    use super::__private::{Build, IntoNode, Props};
    use super::{Event, Handler, Node, Style};
    use std::fmt::Display;
    use std::rc::Rc;

    /// A `class`/`className` value: a string the run time compiles, or one `view!` compiled.
    pub enum Class {
        Text(String),
        Compiled(Style),
    }

    impl From<&str> for Class {
        fn from(text: &str) -> Self {
            Class::Text(text.to_owned())
        }
    }

    impl From<Style> for Class {
        fn from(style: Style) -> Self {
            Class::Compiled(style)
        }
    }

    #[derive(Default)]
    pub struct El {
        attrs: Vec<(String, String)>,
        style: Option<Style>,
        class: Vec<Class>,
        handlers: Vec<(String, Handler)>,
        children: Vec<Node>,
    }

    impl El {
        /// TSX's `styleWithClassName`: the class strings joined, the style's keys winning. A
        /// compiled class is merged by key here; the real run time applies `classes_with_style`'s
        /// per-variant rule to it.
        fn final_style(&self) -> Option<Style> {
            let style = self.style.clone().unwrap_or_default();
            let mut texts = Vec::new();
            let mut compiled = Style::new();
            for class in &self.class {
                match class {
                    Class::Text(text) => texts.push(text.as_str()),
                    Class::Compiled(c) => compiled = compiled.merge(c),
                }
            }
            if self.class.is_empty() {
                return self.style.clone();
            }
            let text = tarve_style::classes::classes_with_style(&texts.join(" "), &style);
            Some(compiled.merge(&text))
        }
    }

    pub struct ElBuilder(El);

    impl Props for El {
        type Builder = ElBuilder;
        fn builder() -> ElBuilder {
            ElBuilder(El::default())
        }
    }

    impl Build for ElBuilder {
        type Output = El;
        fn build(self) -> El {
            self.0
        }
    }

    macro_rules! attrs {
        ($($name:ident)*) => {
            impl ElBuilder {$(
                pub fn $name(mut self, value: impl Display) -> Self {
                    self.0.attrs.push((stringify!($name).trim_start_matches("r#").to_owned(), value.to_string()));
                    self
                }
            )*}
        };
    }
    attrs!(id title width height href value r#type r#for r#loop key aria_label data_x data_1
        xlink_href disabled placeholder checked variant level);

    impl super::__private::BuiltIn for ElBuilder {}

    impl ElBuilder {
        pub fn onClick(mut self, f: impl Fn(Event) + 'static) -> Self {
            self.0.handlers.push(("onClick".to_owned(), Rc::new(f)));
            self
        }

        pub fn style(mut self, style: Style) -> Self {
            self.0.style = Some(style);
            self
        }

        pub fn class(mut self, class: impl Into<Class>) -> Self {
            self.0.class.insert(0, class.into());
            self
        }

        pub fn className(mut self, class: impl Into<Class>) -> Self {
            self.0.class.push(class.into());
            self
        }

        pub fn glass(mut self, options: super::GlassOptions) -> Self {
            self.0
                .attrs
                .push(("glass".to_owned(), format!("{options:?}")));
            self
        }
    }

    /// An intrinsic element's object-valued prop, implemented by hand.
    impl super::__private::Member<{ super::__private::key("glass") }> for ElBuilder {
        type Value = super::GlassOptions;
        type Output = Self;
        fn member(self, value: super::GlassOptions) -> Self {
            self.glass(value)
        }
    }

    impl ElBuilder {
        pub fn spread(mut self, attrs: Vec<(&str, &str)>) -> Self {
            self.0
                .attrs
                .extend(attrs.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())));
            self
        }

        pub fn r#ref(mut self, slot: &std::cell::Cell<bool>) -> Self {
            slot.set(true);
            self.0.attrs.push(("ref".to_owned(), "set".to_owned()));
            self
        }

        pub fn children(mut self, children: impl IntoNode) -> Self {
            self.0.children.push(children.into_node());
            self
        }
    }

    macro_rules! tags {
        ($($tag:ident)*) => {$(
            pub fn $tag(el: El) -> Node {
                Node::Element {
                    tag: stringify!($tag).trim_start_matches("r#").to_owned(),
                    style: el.final_style(),
                    attrs: el.attrs,
                    handlers: el.handlers,
                    children: el.children,
                }
            }
        )*};
    }
    tags!(div span p ul li button a img input label svg rect my_el svg_rect section h1 b i u r#use);
}
