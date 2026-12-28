//! Object literals of markup, typed when they compile and costing nothing at run time:
//! `glass={{ tint: "#f00a" }}` is `p.__object::<{ key("glass") }, _>(|o| o.tint("#f00a"))`, the
//! options type the prop takes built from its default by one setter call per member;
//! `options={[{ value: "a" }, more]}` is `p.__list::<{ key("options") }, _>(|l| l.item(|o|
//! o.value("a")).value(more))`. A member the options type lacks, or a value of the wrong type, is
//! a compile error on that member.
//!
//! A prop takes object literals through a `Member` impl naming the type it holds: `props!` writes
//! one for a setter marked `{object: GlassOptions}` or `{list: SelectOption}`, `#[component]` and
//! `#[derive(Props)]` for every field. The options type itself is declared with `options!` (its
//! setters, `spread`, `FromOptions`, a `Member` per member and the members `describe` lists) or
//! with `#[derive(Options)]` in an app.
use crate::surface::PropInfo;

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

/// A name as markup writes it: `r#type` is `type`.
#[doc(hidden)]
pub const fn unraw(name: &str) -> &str {
    match name.as_bytes() {
        [b'r', b'#', ..] => name.split_at(2).1,
        _ => name,
    }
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
    /// A style type (`Style`, `BoundStyle`, wrapped or not): an app's component's object literal
    /// that is a style becomes one as `style={{ .. }}` does, a static when all literal
    /// (`ObjectExt::__style_or_object`).
    const STYLE: bool = false;
    /// The value of a style literal, for a style type.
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

impl<T: FromOptions> FromOptions for crate::Prop<T> {
    type Options = T::Options;
    fn from_options(options: T::Options) -> Self {
        crate::Prop::Static(T::from_options(options))
    }
    const STYLE: bool = T::STYLE;
    fn from_style(style: StyleArg) -> Self {
        crate::Prop::Static(T::from_style(style))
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

impl<T: FromList> FromList for crate::Prop<T> {
    type List = T::List;
    fn from_list(list: T::List) -> Self {
        crate::Prop::Static(T::from_list(list))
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

    /// An app's object literal item that is a style (`ObjectExt::__style_or_object`).
    pub fn __item_or_style<F: FnOnce(Arm<T::Options>) -> Built<T::Options>>(
        mut self,
        f: F,
    ) -> Self {
        self.0.push(
            match (
                T::STYLE,
                f(if T::STYLE {
                    Arm::Style
                } else {
                    Arm::Options(Default::default())
                }),
            ) {
                (true, Built::Style(style)) => T::from_style(style),
                (false, Built::Options(options)) => T::from_options(options),
                _ => unreachable!("`view!` answers each arm with its own form"),
            },
        );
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
    /// It holds a style type (`FromOptions::STYLE`).
    const STYLE: bool = false;
    fn set_object(self, options: Self::Options) -> Self::Output;
    /// `set_object` under the name `view!` wrote it by: a map keeps it.
    fn set_named(self, name: &'static str, options: Self::Options) -> Self::Output {
        let _ = name;
        self.set_object(options)
    }
    /// A style literal's value, for a style type.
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
    /// `set_list` under the name `view!` wrote it by: a map keeps it.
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
/// `p.__object::<{ key("glass") }, _>(|o| o.tint("red"))`) or an array holding some
/// (`p.__list::<{ key("items") }, _>(|l| l.item(..).value(..).extend(..))`): the prop's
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

    /// A map's object literal, its keys data (`uniforms={{ time: 1 }}`, a prop whose TSX type is
    /// `Record<string, T>`): `p.__map::<{ key("uniforms") }, _>(|m| m.entry("time", 1))`.
    fn __map<const K: u64, F>(self, f: F) -> <Self as MapProp<K>>::Output
    where
        Self: MapProp<K>,
        F: FnOnce(<Self as MapProp<K>>::Map) -> <Self as MapProp<K>>::Map,
    {
        let map = f(Default::default());
        self.set_map(map)
    }

    /// An app's component's object literal (`__object` named: a map keeps its key).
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

    /// An app's component's array holding object literals (`__list` named).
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

    /// An app's component's object literal that is a style, in both forms (`view!` cannot know
    /// the prop's type): `f(Arm::Style)` answers the style `style={{ .. }}` writes (a static when
    /// all literal), `f(Arm::Options(o))` the setters on `o`. A style type takes the first, any
    /// other the second; the choice is a constant, so the other arm is dead code.
    fn __style_or_object<const K: u64, F>(
        self,
        name: &'static str,
        f: F,
    ) -> <Self as ObjectProp<K>>::Output
    where
        Self: ObjectProp<K>,
        F: FnOnce(Arm<<Self as ObjectProp<K>>::Options>) -> Built<<Self as ObjectProp<K>>::Options>,
    {
        if <Self as ObjectProp<K>>::STYLE {
            match f(Arm::Style) {
                Built::Style(style) => self.set_style(name, style),
                Built::Options(_) => unreachable!("`view!` answers each arm with its own form"),
            }
        } else {
            match f(Arm::Options(Default::default())) {
                Built::Options(options) => self.set_named(name, options),
                Built::Style(_) => unreachable!("`view!` answers each arm with its own form"),
            }
        }
    }

    /// A string literal outside the union TSX closes a prop of one of tarve's components on, on a
    /// tag of that component's name: `p.__refuse(|b| refused((&Refuse(b)).verdict()))`, the view's
    /// `refused` bounded by a trait of its own carrying the error. The builder's type decides:
    /// tarve's answers `Refused`, an error at the literal; an app's component of the same name
    /// answers `Accepted`, its prop's type taking the string. The closure is never called.
    fn __refuse<F: FnOnce(&Self)>(self, check: F) -> Self {
        let _ = check;
        self
    }
}

impl<T> ObjectExt for T {}

/// A builder of tarve's own (an element's, a component's), as against an app's (`__refuse`).
#[doc(hidden)]
pub trait BuiltIn {}

/// A builder `__refuse` asks: `(&Refuse(b)).verdict()` is `Refused` for a `BuiltIn` one, else
/// `Accepted`.
#[doc(hidden)]
pub struct Refuse<'a, B>(pub &'a B);

#[doc(hidden)]
pub struct Accepted;

#[doc(hidden)]
pub struct Refused;

#[doc(hidden)]
pub trait RefuseBuiltIn {
    fn verdict(&self) -> Refused {
        Refused
    }
}

impl<B: BuiltIn> RefuseBuiltIn for Refuse<'_, B> {}

#[doc(hidden)]
pub trait RefuseApp {
    fn verdict(&self) -> Accepted {
        Accepted
    }
}

impl<B> RefuseApp for &Refuse<'_, B> {}

const RENDER_ITEM: u64 = key("renderItem");

/// `renderItem={|item| …}` and `renderItem={|item, _| …}`, which `view!` writes as
/// `.renderItemAlone(..)` and `.renderItemUnread(..)`: tarve's lists define both (a row that only
/// moves is not rendered again); on an app's component, which `view!` cannot tell from one by its
/// name, they are its `renderItem` prop given the closure as written.
#[doc(hidden)]
#[allow(non_snake_case)]
pub trait RenderItemMember: Sized {
    fn renderItemAlone<V>(self, render: V) -> <Self as Member<RENDER_ITEM>>::Output
    where
        Self: Member<RENDER_ITEM>,
        V: crate::props::IntoProp<<Self as Member<RENDER_ITEM>>::Value>,
    {
        self.member(render.into_prop())
    }

    fn renderItemUnread<V>(self, render: V) -> <Self as Member<RENDER_ITEM>>::Output
    where
        Self: Member<RENDER_ITEM>,
        V: crate::props::IntoProp<<Self as Member<RENDER_ITEM>>::Value>,
    {
        self.member(render.into_prop())
    }
}

impl<T> RenderItemMember for T {}

/// Which form `__style_or_object` asks a literal for.
pub enum Arm<O> {
    Style,
    Options(O),
}

/// A literal's answer to an `Arm`.
pub enum Built<O> {
    Style(StyleArg),
    Options(O),
}

/// A style literal's value: a static (all literal) or with bound values.
pub enum StyleArg {
    Static(tarve_style::Style),
    Bound(crate::style::BoundStyle),
}

impl From<tarve_style::Style> for StyleArg {
    fn from(style: tarve_style::Style) -> Self {
        StyleArg::Static(style)
    }
}

impl From<crate::style::BoundStyle> for StyleArg {
    fn from(style: crate::style::BoundStyle) -> Self {
        StyleArg::Bound(style)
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

impl<T: FromMap> FromMap for crate::Prop<T> {
    type Map = T::Map;
    fn from_map(map: T::Map) -> Self {
        crate::Prop::Static(T::from_map(map))
    }
}

/// The entries of a map's object literal, in order. Its methods are `__`-named: a map's own keys
/// are methods on it too (`MapEntries`).
pub struct ObjectMap<T>(Vec<(String, T)>);

impl<T> Default for ObjectMap<T> {
    fn default() -> Self {
        ObjectMap(Vec::new())
    }
}

impl<T> ObjectMap<T> {
    pub fn __entry(mut self, key: &str, value: impl crate::IntoProp<T>) -> Self {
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
    /// An object literal value.
    pub fn __entry_object<F: FnOnce(T::Options) -> T::Options>(mut self, key: &str, f: F) -> Self {
        const {
            assert!(
                !T::STYLE,
                "an object literal that is not a style, where a style goes"
            )
        };
        self.0
            .push((key.to_owned(), T::from_options(f(Default::default()))));
        self
    }
}

impl<T: FromList> ObjectMap<T> {
    /// An array value holding object literals.
    pub fn __entry_list<F: FnOnce(T::List) -> T::List>(mut self, key: &str, f: F) -> Self {
        self.0
            .push((key.to_owned(), T::from_list(f(Default::default()))));
        self
    }
}

/// A map an app's component takes (`Vec<(String, T)>`) is written as options are: `view!` gives
/// the keys its object literals write as methods of a trait of the view (`o.time(1)` is
/// `MapEntries::map_entry(o, "time", 1)`), implemented for `ObjectMap`; an object or array value
/// comes named (`ObjectExt::__member_object`).
impl<T> FromOptions for Vec<(String, T)> {
    type Options = ObjectMap<T>;
    fn from_options(map: ObjectMap<T>) -> Self {
        map.0
    }
}

/// What `view!`'s trait of map keys writes through.
pub trait MapEntries: Sized {
    type Value;
    fn map_entry<V: crate::IntoProp<Self::Value>>(self, key: &'static str, value: V) -> Self;
}

impl<T> MapEntries for ObjectMap<T> {
    type Value = T;
    fn map_entry<V: crate::IntoProp<T>>(self, key: &'static str, value: V) -> Self {
        self.__entry(key, value)
    }
}

/// A map's object value, under its key.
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

/// A map's array value holding object literals, under its key.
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

/// The options of a style type, which has none: the setters `__style_or_object` holds beside a
/// style (its `Arm::Options` arm, never taken for a style type) only type-check, and do nothing.
/// The view's trait of style keys gives it a method per style key the view's literals write, so a
/// name that is no style key is a compile error on that name. Not an empty enum: a call returning
/// one ends what follows, and the values given later in a chain would read as never used.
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

/// What `view!`'s trait of style keys writes through.
pub trait StyleEntry<V, M>: Sized {
    fn style_entry(self, key: &'static str, value: V) -> Self;
}

impl<V> StyleEntry<V, ()> for StyleOptions {
    fn style_entry(self, _: &'static str, _: V) -> Self {
        self
    }
}

/// `FromOptions::from_options` of a style type: `view!` gives a style type a style only.
fn no_options<T>(_: StyleOptions) -> T {
    unreachable!("a style type takes a style (`ObjectExt::__style_or_object`)")
}

impl FromOptions for crate::style::BoundStyle {
    type Options = StyleOptions;
    fn from_options(options: StyleOptions) -> Self {
        no_options(options)
    }
    const STYLE: bool = true;
    fn from_style(style: StyleArg) -> Self {
        match style {
            StyleArg::Static(style) => style.into(),
            StyleArg::Bound(style) => style,
        }
    }
}

/// A literal with bound values is read once, as a prop of this type is.
impl FromOptions for tarve_style::Style {
    type Options = StyleOptions;
    fn from_options(options: StyleOptions) -> Self {
        no_options(options)
    }
    const STYLE: bool = true;
    fn from_style(style: StyleArg) -> Self {
        match style {
            StyleArg::Static(style) => style,
            StyleArg::Bound(style) => style.snapshot(),
        }
    }
}

/// What a built-in element's `style` takes, so an app's component may take it as they do.
impl FromOptions for crate::style::StyleProp {
    type Options = StyleOptions;
    fn from_options(options: StyleOptions) -> Self {
        no_options(options)
    }
    const STYLE: bool = true;
    fn from_style(style: StyleArg) -> Self {
        crate::style::StyleProp::Bound(crate::style::BoundStyle::from_style(style))
    }
}

/// The row type's field named `K` (`key("name")`), as `tarve::record!` writes one per field: a
/// column's literal `key` or `accessor` (`Field<K>`) reads it directly, and a name the row has no
/// field of is a compile error on that literal.
#[diagnostic::on_unimplemented(
    message = "`{Self}` has no field of this name",
    label = "not a field of `{Self}`"
)]
pub trait HasField<const K: u64> {
    type Value;
    fn get(&self) -> &Self::Value;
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
impl<const K: u64> crate::IntoProp<String> for Field<K> {
    fn into_prop(self) -> String {
        self.0.to_owned()
    }
}

/// An options type's members, as `surface::describe` lists them (written by `options!`).
pub trait OptionsInfo {
    const MEMBERS: &'static [PropInfo];
}

/// Declares an options type (what an object literal of markup builds) and writes from the same
/// list what `#[derive(Options)]` writes — `Default` from the field defaults (`= value`, else
/// `Default::default()`), a setter per member taking `impl IntoProp<Type>`, `spread` for `{
/// ...base }`, `FromOptions`, a `Member` per member (so a member holding options takes a nested
/// object literal), the plain `Prop` value — and the members `describe` lists. A member is named
/// as TSX names it: `read_only: bool as readOnly`; `=> Inner` lists the members of the options
/// type it holds.
///
/// ```ignore
/// options! {
///     /// One option of a Select.
///     #[derive(Clone, Debug, PartialEq)]
///     pub struct SelectOption {
///         pub value: String,
///         pub label: String,
///         pub disabled: bool,
///     }
/// }
/// ```
///
/// `pub struct AriaOptions(Aria) { .. }` wraps a type of another crate: the setters write its
/// fields (`aria.label as label` a nested one), the wrapped type is `FromOptions` too and the
/// wrapper converts into it (`IntoProp<Prop<Aria>>`). The struct's derives are written by hand
/// (with `Default` for a wrapper).
#[macro_export]
macro_rules! options {
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident {
            $(
                $(#[$field_meta:meta])*
                $field_vis:vis $field:ident : $type:ty $(as $tsx:ident)? $(= $default:expr)? $(=> $inner:ty)?
            ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        $vis struct $name {
            $($(#[$field_meta])* $field_vis $field: $type,)*
        }

        impl ::core::default::Default for $name {
            fn default() -> Self {
                Self { $($field: $crate::options!(@default $($default)?),)* }
            }
        }

        #[allow(non_snake_case)]
        impl $name {
            $($crate::options!(@setter [$field] $type, $field $($tsx)?);)*

            /// `{ ...base }`: every member from `base`.
            pub fn spread(self, base: Self) -> Self {
                base
            }
        }

        impl $crate::IntoProp<$crate::Prop<$name>> for $name {
            fn into_prop(self) -> $crate::Prop<$name> {
                $crate::Prop::Static(self)
            }
        }

        impl $crate::StandIn for $name {
            fn stand_in() -> Self {
                ::core::default::Default::default()
            }
        }

        $crate::options!(@common $name, [$($field $(as $tsx)? : $type [$field] $(=> $inner)?),*]);
    };
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident($wrapped:ty) {
            $(
                $first:ident $(. $rest:ident)* : $type:ty $(as $tsx:ident)? $(=> $inner:ty)?
            ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        $vis struct $name(pub $wrapped);

        #[allow(non_snake_case)]
        impl $name {
            $($crate::options!(@setter [0 . $first $(. $rest)*] $type, $first $($tsx)?);)*

            /// `{ ...base }`: every member from `base`.
            pub fn spread(self, base: Self) -> Self {
                base
            }
        }

        impl ::core::convert::From<$name> for $wrapped {
            fn from(options: $name) -> Self {
                options.0
            }
        }

        impl $crate::IntoProp<$crate::Prop<$wrapped>> for $name {
            fn into_prop(self) -> $crate::Prop<$wrapped> {
                $crate::Prop::Static(self.0)
            }
        }

        impl $crate::IntoPropValue<$wrapped> for $name {
            fn into_prop_value(self) -> $wrapped {
                self.0
            }
        }

        impl $crate::StandIn for $wrapped {
            fn stand_in() -> Self {
                <$name as ::core::default::Default>::default().0
            }
        }

        impl $crate::__private::FromOptions for $wrapped {
            type Options = $name;
            fn from_options(options: $name) -> Self {
                options.0
            }
        }

        $crate::options!(@common $name, [$($first $(as $tsx)? : $type [0 . $first $(. $rest)*] $(=> $inner)?),*]);
    };
    (@common $name:ident, [$($first:ident $(as $tsx:ident)? : $type:ty [$($path:tt)*] $(=> $inner:ty)?),*]) => {
        impl $crate::__private::FromOptions for $name {
            type Options = Self;
            fn from_options(options: Self) -> Self {
                options
            }
        }

        $(
            impl $crate::__private::Member<{ $crate::__private::key($crate::object::unraw($crate::options!(@name $first $($tsx)?))) }> for $name {
                type Value = $type;
                type Output = Self;
                fn member(mut self, value: $type) -> Self {
                    self.$($path)* = value;
                    self
                }
            }
        )*

        impl $crate::object::OptionsInfo for $name {
            const MEMBERS: &'static [$crate::__private::PropInfo] = &[$(
                $crate::__private::PropInfo {
                    name: $crate::object::unraw($crate::options!(@name $first $($tsx)?)),
                    values: &[],
                    members: $crate::options!(@members $($inner)?),
                },
            )*];
        }
    };
    (@default) => { ::core::default::Default::default() };
    (@default $default:expr) => { $default };
    (@name $field:ident) => { ::core::stringify!($field) };
    (@name $field:ident $tsx:ident) => { ::core::stringify!($tsx) };
    (@members) => { &[] };
    (@members $inner:ty) => { <$inner as $crate::object::OptionsInfo>::MEMBERS };
    (@setter [$($path:tt)*] $type:ty, $field:ident) => {
        pub fn $field(mut self, value: impl $crate::IntoProp<$type>) -> Self {
            self.$($path)* = $crate::IntoProp::into_prop(value);
            self
        }
    };
    (@setter [$($path:tt)*] $type:ty, $field:ident $tsx:ident) => {
        pub fn $tsx(mut self, value: impl $crate::IntoProp<$type>) -> Self {
            self.$($path)* = $crate::IntoProp::into_prop(value);
            self
        }
    };
}
pub use options;

#[cfg(test)]
mod tests {
    use crate::__private::View;
    use crate::prelude::*;
    use crate::style::{BoundStyle, StyleProp};
    use crate::testing::Headless;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    thread_local! {
        static SEEN: RefCell<Vec<BoundStyle>> = const { RefCell::new(Vec::new()) };
    }

    #[component]
    fn Probe(
        #[prop(optional)] look: Option<BoundStyle>,
        #[prop(optional)] plain: Option<Style>,
        #[prop(optional)] prop: Option<StyleProp>,
    ) -> impl View {
        SEEN.with_borrow_mut(|seen| {
            seen.extend(look);
            seen.extend(plain.map(BoundStyle::from));
            seen.extend(prop.map(|prop| match prop {
                StyleProp::Bound(style) => style,
                StyleProp::Dynamic(_) => unreachable!("a literal is a style"),
            }));
        });
        view! { <div/> }
    }

    /// The styles the probes of `app` were given, in order (the app kept running).
    fn seen<V: View + 'static>(app: impl FnOnce() -> V + 'static) -> (Headless, Vec<BoundStyle>) {
        let app = Headless::new(app, None);
        (app, SEEN.with_borrow_mut(std::mem::take))
    }

    /// An app's component's style prop (`BoundStyle`, `StyleProp`, `Style`) reads a literal as
    /// `style!` does: CSS aliases mapped the same, nested states, a bound value at depth bound.
    #[test]
    fn an_app_style_prop_reads_as_style() {
        let level = Rc::new(Cell::new(0.25));
        let (look, prop) = (level.clone(), level.clone());
        let (_app, seen) = seen(move || {
            view! {
                <Probe look={{ color: "red", backgroundColor: "#fff", borderRadius: 4, flexDirection: "row",
                    alignItems: "center", justifyContent: "end", flexWrap: "wrap", gridAutoFlow: "column",
                    hover: { color: "blue", opacity: move || look.get() } }}
                    prop={{ color: "red", hover: { backgroundColor: "#000", opacity: move || prop.get() } }}
                    plain={{ color: "red", alignItems: "center" }}/>
            }
        });
        let read = level.clone();
        let look = crate::__private::style! { color: "red", backgroundColor: "#fff", borderRadius: 4, flexDirection: "row",
        alignItems: "center", justifyContent: "end", flexWrap: "wrap", gridAutoFlow: "column",
        hover: { color: "blue", opacity: move || read.get() } };
        let read = level.clone();
        let prop = crate::__private::style! { color: "red", hover: { backgroundColor: "#000", opacity: move || read.get() } };
        let plain = crate::__private::style! { color: "red", alignItems: "center" };
        let [got_look, got_plain, got_prop] = &seen[..] else {
            panic!("three styles")
        };
        let before = got_look.snapshot();
        for (got, expected, bound) in [
            (got_look, &look, 1),
            (got_plain, &plain, 0),
            (got_prop, &prop, 1),
        ] {
            assert_eq!(got.snapshot(), expected.snapshot());
            assert_eq!((got.bound.len(), expected.bound.len()), (bound, bound));
        }
        level.set(0.75);
        assert_ne!(got_look.snapshot(), before, "bound, not read once");
        assert_eq!(got_look.snapshot(), look.snapshot());
        assert_eq!(got_prop.snapshot(), prop.snapshot());
    }

    /// A literal of literals given a style prop is the static `style={{ .. }}` writes.
    #[test]
    fn an_app_style_prop_takes_a_static() {
        let (_app, seen) = seen(|| view! { <Probe plain={{ padding: 8, opacity: 0.5 }}/> });
        let [got] = &seen[..] else {
            panic!("one style")
        };
        assert_eq!(
            got.snapshot(),
            crate::__private::style! { padding: 8, opacity: 0.5 }.snapshot()
        );
        assert!(got.bound.is_empty());
    }
}
