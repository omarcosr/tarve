//! `<DataGrid columns rows rowKey height rowHeight offset overscan sort sortMode filter filterMode
//! selectionMode selectedKeys empty onSortChange onSelectionChange onRowActivate onScroll
//! onColumnResize onColumnReorder onCommit>` (packages/core/src/desktop-controls.ts `DataGrid`): a
//! virtualized, controlled grid of the app's rows, sorted and filtered here (`local`) or by the app
//! (`manual`), with row selection as desktop grids do (`collection_selection`). Frozen, resizable,
//! reorderable and editable columns as TSX's: frozen or resizable ones make it scroll sideways,
//! editable ones give each cell keyboard focus.
//!
//! Rows are the app's type, `R: Record`: a column reads its cells with `value` (`|row, _|
//! row.name.as_str().into()`), else the row's field its `key` names: directly where `view!` gave
//! the key as a field of the row type (a name it has no field of does not compile), else by name
//! (`Record::field`); `tarve::record!` writes both. Only the rows in view are built, each kept by its key while it shows:
//! scrolling builds the rows that come into view, a change of the selection restyles the rows in
//! view, a change of a row's data updates its cells in place. Sorting and filtering keep an order of
//! row indices; nothing per row but those indices and the keys' index is held.
//! Differs from TSX: a change of how the columns are built (frozen, resizable, reorderable or editable ones; sideways scrolling; cell focus) builds the header and the rows again, where TSX's re-render renders them over.
//! Differs from TSX: a custom editor's `id` and `label` are fixed while its edit is open (`DataGridEditor`'s `String`s), where TSX's re-render passes them again.
//! Differs from TSX: `rowKey` and a column's `value`, `render`, `compare`, `editable` and `validate` take the row by reference (`&R`), where TSX passes the row object.
use super::collection_selection::{Collection, IntoCollection, SelectionGesture, click_gesture, key_gesture, next_selection};
use super::part_ids::PartIds;
use super::virtual_list::{ListKey, VirtualList};
use super::{For, Input, Pressable, Row, Show, Text, View};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{self, D_PROPS, Node};
use crate::elements::{CONTROL, ControlProps, ElementProps, Tag};
use crate::event::{DragEnd, DragMove, ON_DOUBLE_CLICK, ON_KEY_DOWN, On, Point, PointerDetails, TypeAhead};
use crate::object::{Field, FromOptions, HasField, Member, OptionsInfo, key};
use crate::props::{Callback, IntoProp, Prop, create};
use crate::props::markers::{FromComputed, FromSignal, Plain, Reactive};
use crate::reactive::{Computed, Signal, computed, effect, enter_component, exit_component, on_cleanup, on_mount, signal, untrack};
use crate::state::Direction;
use crate::style::{Style, StyleKey, StyleProp, tokens};
use crate::surface::{PropInfo, TagInfo, props};
use crate::view::View as Viewable;
use rustc_hash::{FxHashMap, FxHashSet, FxHasher};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::rc::Rc;
use tarve_native::host::{Aria, AriaToken, Command};
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides, StyleValue};

/// A row's key (`rowKey`): a number or a string, the two never equal.
pub type DataGridKey = ListKey;

/// What `selectedKeys` holds: numbers or strings.
#[doc(hidden)]
pub trait IntoDataGridKey: Into<ListKey> + Clone + 'static {}
impl<K: Into<ListKey> + Clone + 'static> IntoDataGridKey for K {}

crate::options! {
    /// The column the rows are sorted by and which way (`{ column: "name", direction: "asc" }`):
    /// `direction` is `asc` or `desc`.
    #[derive(Clone, Debug, PartialEq)]
    pub struct DataGridSort {
        pub column: String,
        pub direction: String,
    }
}

impl DataGridSort {
    pub fn new(column: impl Into<String>, direction: impl Into<String>) -> Self {
        Self { column: column.into(), direction: direction.into() }
    }

    fn ascending(&self) -> bool {
        self.direction == "asc"
    }
}

impl IntoProp<Prop<Option<DataGridSort>>> for DataGridSort {
    fn into_prop(self) -> Prop<Option<DataGridSort>> {
        Prop::Static(Some(self))
    }
}

impl crate::props::IntoPropValue<Option<DataGridSort>> for DataGridSort {
    fn into_prop_value(self) -> Option<DataGridSort> {
        Some(self)
    }
}

/// A cell's value: what a column shows, sorts, filters and edits by (TSX's `unknown` of a cell).
/// Text borrows from the row where it can.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum CellValue<'a> {
    #[default]
    None,
    Bool(bool),
    Number(f64),
    Text(Cow<'a, str>),
}

impl CellValue<'_> {
    /// The value, owning its text.
    pub fn into_owned(self) -> CellValue<'static> {
        match self {
            Self::None => CellValue::None,
            Self::Bool(value) => CellValue::Bool(value),
            Self::Number(value) => CellValue::Number(value),
            Self::Text(text) => CellValue::Text(Cow::Owned(text.into_owned())),
        }
    }

    pub fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }

    /// The value as text, as TSX's `String(value ?? "")` writes it.
    pub fn text(&self) -> Cow<'_, str> {
        match self {
            Self::None => Cow::Borrowed(""),
            Self::Bool(value) => Cow::Borrowed(if *value { "true" } else { "false" }),
            Self::Number(value) => Cow::Owned(number_text(*value)),
            Self::Text(text) => Cow::Borrowed(text),
        }
    }
}

/// A number as JavaScript's `String(number)` writes it.
fn number_text(value: f64) -> String {
    if value.is_infinite() {
        return if value > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    format!("{value}")
}

macro_rules! number_cells {
    ($($type:ty),*) => {$(
        impl From<$type> for CellValue<'_> {
            fn from(value: $type) -> Self {
                Self::Number(value as f64)
            }
        }
        impl From<&$type> for CellValue<'_> {
            fn from(value: &$type) -> Self {
                Self::Number(*value as f64)
            }
        }
    )*};
}
number_cells!(f64, f32, i8, i16, i32, i64, u8, u16, u32, u64, usize, isize);

impl From<bool> for CellValue<'_> {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<&bool> for CellValue<'_> {
    fn from(value: &bool) -> Self {
        Self::Bool(*value)
    }
}

impl<'a> From<&'a str> for CellValue<'a> {
    fn from(text: &'a str) -> Self {
        Self::Text(Cow::Borrowed(text))
    }
}

impl<'a> From<&'a String> for CellValue<'a> {
    fn from(text: &'a String) -> Self {
        Self::Text(Cow::Borrowed(text))
    }
}

impl From<String> for CellValue<'_> {
    fn from(text: String) -> Self {
        Self::Text(Cow::Owned(text))
    }
}

// Each type of its own: an impl over any `T: Into<CellValue>` recurses through `Option<Option<..>>`
// while an argument's type is still being inferred.
macro_rules! option_cells {
    ($($type:ty),*) => {$(
        impl From<Option<$type>> for CellValue<'_> {
            fn from(value: Option<$type>) -> Self {
                value.map_or(Self::None, Into::into)
            }
        }
        impl<'a> From<&'a Option<$type>> for CellValue<'a> {
            fn from(value: &'a Option<$type>) -> Self {
                value.as_ref().map_or(Self::None, Into::into)
            }
        }
    )*};
}
option_cells!(f64, f32, i8, i16, i32, i64, u8, u16, u32, u64, usize, isize, bool, String);

impl<'a> From<Option<&'a str>> for CellValue<'a> {
    fn from(value: Option<&'a str>) -> Self {
        value.map_or(Self::None, Into::into)
    }
}

/// What a grid's rows may be: read by name where a column gives no `value` (TSX
/// `row[column.key]`), and cloned into the callbacks that hand one to the app.
pub trait Record: Clone + 'static {
    /// The field named `key` (none by default: such a column shows nothing).
    fn field(&self, key: &str) -> CellValue<'_> {
        let _ = key;
        CellValue::None
    }
}

impl Record for () {}

/// A struct of fields an object literal writes (`rows={[{ id: 1, name: "a" }]}`) and a grid reads
/// by name (`Record`): the options type `options!` writes, `Clone`, `Debug` and `PartialEq`, and
/// a `Record` whose `field` gives each field by its name.
///
/// ```ignore
/// tarve::record! {
///     pub struct Person { pub id: f64, pub name: String }
/// }
/// ```
#[macro_export]
macro_rules! record {
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident { $($(#[$field_meta:meta])* $field_vis:vis $field:ident : $type:ty),* $(,)? }
    ) => {
        $crate::options! {
            $(#[$meta])*
            #[derive(Clone, Debug, PartialEq)]
            $vis struct $name { $($(#[$field_meta])* $field_vis $field: $type),* }
        }

        impl $crate::components::Record for $name {
            fn field(&self, key: &str) -> $crate::components::CellValue<'_> {
                match key {
                    $(::core::stringify!($field) => $crate::components::CellValue::from(&self.$field),)*
                    _ => $crate::components::CellValue::None,
                }
            }
        }

        $(
            impl $crate::__private::HasField<{ $crate::__private::key(::core::stringify!($field)) }> for $name {
                type Value = $type;
                fn get(&self) -> &$type {
                    &self.$field
                }
            }
        )*
    };
}

type FieldFn<R> = for<'a> fn(&'a R) -> CellValue<'a>;

/// What a column's `key` takes: any name, read from the row by `Record::field`, or a field of the
/// row type, read directly. `view!` gives a string literal there as a field where no `value` or
/// `render` gives the cell, so a name the row has no field of is a compile error:
///
/// ```compile_fail,E0277
/// use tarve::prelude::*;
/// tarve::record! { pub struct Person { pub id: f64, pub name: String } }
/// fn grid(rows: Vec<Person>) -> Node {
///     view! { <DataGrid<Person> rows={rows} rowKey={|row: &Person, _| row.id} columns={[{ key: "nmae", header: "Name" }]} /> }
/// }
/// ```
pub trait IntoColumnKey<R> {
    fn into_key(self) -> (String, Option<FieldFn<R>>);
}

impl<R> IntoColumnKey<R> for &str {
    fn into_key(self) -> (String, Option<FieldFn<R>>) {
        (self.to_owned(), None)
    }
}

impl<R> IntoColumnKey<R> for String {
    fn into_key(self) -> (String, Option<FieldFn<R>>) {
        (self, None)
    }
}

impl<R: HasField<K>, const K: u64> IntoColumnKey<R> for Field<K>
where
    for<'a> CellValue<'a>: From<&'a R::Value>,
{
    fn into_key(self) -> (String, Option<FieldFn<R>>) {
        (self.0.to_owned(), Some(read_field::<R, K>))
    }
}

/// Rows of no type have no fields: any `key` is a name, read by `Record::field` (nothing).
impl<const K: u64> IntoColumnKey<()> for Field<K> {
    fn into_key(self) -> (String, Option<FieldFn<()>>) {
        (self.0.to_owned(), None)
    }
}

fn read_field<R: HasField<K>, const K: u64>(row: &R) -> CellValue<'_>
where
    for<'a> CellValue<'a>: From<&'a R::Value>,
{
    CellValue::from(row.get())
}

/// A column's header: text, or a view built each time the header is.
#[derive(Clone)]
pub enum ColumnHeader {
    Text(String),
    View(Rc<dyn Fn() -> Node>),
}

impl Default for ColumnHeader {
    fn default() -> Self {
        Self::Text(String::new())
    }
}

/// What `header` takes: text or a closure building a view.
pub trait IntoHeader<M> {
    fn into_header(self) -> ColumnHeader;
}

impl IntoHeader<Plain> for &str {
    fn into_header(self) -> ColumnHeader {
        ColumnHeader::Text(self.to_string())
    }
}

impl IntoHeader<Plain> for String {
    fn into_header(self) -> ColumnHeader {
        ColumnHeader::Text(self)
    }
}

impl<F: Fn() -> V + 'static, V: Viewable> IntoHeader<Reactive> for F {
    fn into_header(self) -> ColumnHeader {
        ColumnHeader::View(Rc::new(move || self().into_node()))
    }
}

/// Whether a column's cells edit: never, always, or as a closure says of each row.
pub enum Editable<R: 'static> {
    No,
    Yes,
    If(RowTest<R>),
}

impl<R> Clone for Editable<R> {
    fn clone(&self) -> Self {
        match self {
            Self::No => Self::No,
            Self::Yes => Self::Yes,
            Self::If(test) => Self::If(test.clone()),
        }
    }
}

impl<R> Editable<R> {
    fn any(&self) -> bool {
        !matches!(self, Self::No)
    }

    fn of(&self, row: &R, index: usize) -> bool {
        match self {
            Self::No => false,
            Self::Yes => true,
            Self::If(test) => test(row, index),
        }
    }
}

/// What `editable` takes: a flag, or a closure of the row and its index.
pub trait IntoEditable<R, M> {
    fn into_editable(self) -> Editable<R>;
}

impl<R> IntoEditable<R, Plain> for bool {
    fn into_editable(self) -> Editable<R> {
        if self { Editable::Yes } else { Editable::No }
    }
}

impl<R, F: Fn(&R, usize) -> bool + 'static> IntoEditable<R, Reactive> for F {
    fn into_editable(self) -> Editable<R> {
        Editable::If(Rc::new(self))
    }
}

/// How focus leaves a cell whose edit commits: Enter goes `Down`, Shift+Enter `Up`, Tab `Next`,
/// Shift+Tab `Previous`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataGridEditMove {
    Down,
    Up,
    Next,
    Previous,
    Stay,
}

/// An edit a column's `editor` renders: the row, its column, the value (read it in a closure to
/// follow it) and what ends the edit.
pub struct DataGridEditor<R> {
    pub row: R,
    pub index: usize,
    pub column: String,
    /// The value being edited: what typing started the edit with, else `editValue`, else the value.
    pub value: Rc<dyn Fn() -> CellValue<'static>>,
    /// What `validate` said of the last commit, until the value changes.
    pub error: Rc<dyn Fn() -> Option<String>>,
    /// The id of the editor's field: the grid focuses it as the edit starts.
    pub id: String,
    /// The field's accessible name: the column and the row.
    pub label: String,
    pub on_change: Rc<dyn Fn(CellValue<'static>)>,
    /// Validates the value, hands it to `onCommit`, then moves focus (`Stay`: back to the cell).
    pub commit: Rc<dyn Fn(DataGridEditMove)>,
    /// Ends the edit, the cell as it was (Escape).
    pub cancel: Rc<dyn Fn()>,
}

/// An edit `onCommit` receives: the row (its index among `rows` and its key), the column and the
/// value `validate` took.
#[derive(Clone, Debug)]
pub struct DataGridCommit<R> {
    pub row: R,
    pub index: usize,
    pub key: DataGridKey,
    pub column: String,
    pub value: CellValue<'static>,
}

type CellFn<R> = Rc<dyn for<'a> Fn(&'a R, usize) -> CellValue<'a>>;
type RowTest<R> = Rc<dyn Fn(&R, usize) -> bool>;
type RenderFn<R> = Rc<dyn Fn(&R, usize) -> Node>;
type CompareFn<R> = Rc<dyn Fn(&R, &R) -> Ordering>;
type ValidateFn<R> = Rc<dyn Fn(&CellValue<'static>, &R, usize) -> Option<String>>;

/// One column of a DataGrid (`{ key, header, value, width, sortable, … }`).
pub struct DataGridColumn<R: 'static> {
    pub key: String,
    pub header: ColumnHeader,
    /// What a cell holds; else the row's field named `key`.
    pub value: Option<CellFn<R>>,
    /// The row's field `key` names, read directly where `key` was given as one (`IntoColumnKey`).
    pub field: Option<FieldFn<R>>,
    /// What a cell shows in place of its value's text.
    pub render: Option<RenderFn<R>>,
    /// A number (px) or any CSS length; without, the column takes what is left (`flex: 1`).
    pub width: Option<StyleValue>,
    pub align: Option<String>,
    pub sortable: bool,
    /// Whether `filter` looks at it (true).
    pub searchable: bool,
    pub compare: Option<CompareFn<R>>,
    /// Its width changes (`onColumnResize`) as its header's end edge is dragged, to fit its widest
    /// text when the edge is double-clicked, or by 10 px with Ctrl+Left/Right (Option on macOS)
    /// while its header has focus. Needs a numeric `width`; the grid then scrolls sideways.
    pub resizable: bool,
    pub min_width: Option<f64>,
    pub max_width: Option<f64>,
    /// `start` or `end`: it stays at that edge while the others scroll sideways under it.
    pub frozen: Option<String>,
    /// Its header drags onto another's to move it there, or Shift+Left/Right moves it.
    pub reorderable: bool,
    /// Its cells edit in place: F2, Enter, a double click or typing starts an edit, Escape cancels
    /// it, Enter and Tab commit it (`onCommit`) and move on.
    pub editable: Editable<R>,
    /// The value an edit starts from: the column's value by default.
    pub edit_value: Option<CellFn<R>>,
    /// Checks a value before it commits: a message refuses it, keeping the edit open.
    pub validate: Option<ValidateFn<R>>,
    /// Renders the edit in place of the default text field (its field takes `editor.id`).
    pub editor: Option<Rc<dyn Fn(DataGridEditor<R>) -> Node>>,
}

impl<R> Clone for DataGridColumn<R> {
    fn clone(&self) -> Self {
        Self {
            key: self.key.clone(),
            header: self.header.clone(),
            value: self.value.clone(),
            field: self.field,
            render: self.render.clone(),
            width: self.width.clone(),
            align: self.align.clone(),
            sortable: self.sortable,
            searchable: self.searchable,
            compare: self.compare.clone(),
            resizable: self.resizable,
            min_width: self.min_width,
            max_width: self.max_width,
            frozen: self.frozen.clone(),
            reorderable: self.reorderable,
            editable: self.editable.clone(),
            edit_value: self.edit_value.clone(),
            validate: self.validate.clone(),
            editor: self.editor.clone(),
        }
    }
}

impl<R> Default for DataGridColumn<R> {
    fn default() -> Self {
        Self {
            key: String::new(),
            header: ColumnHeader::default(),
            value: None,
            field: None,
            render: None,
            width: None,
            align: None,
            sortable: false,
            searchable: true,
            compare: None,
            resizable: false,
            min_width: None,
            max_width: None,
            frozen: None,
            reorderable: false,
            editable: Editable::No,
            edit_value: None,
            validate: None,
            editor: None,
        }
    }
}

/// The members an object literal sets.
#[allow(non_snake_case)]
impl<R: 'static> DataGridColumn<R> {
    pub fn new(key: impl Into<String>, header: impl Into<String>) -> Self {
        Self { key: key.into(), header: ColumnHeader::Text(header.into()), ..Self::default() }
    }

    pub fn key(mut self, key: impl IntoColumnKey<R>) -> Self {
        (self.key, self.field) = key.into_key();
        self
    }

    pub fn header<M>(mut self, header: impl IntoHeader<M>) -> Self {
        self.header = header.into_header();
        self
    }

    pub fn value(mut self, value: impl for<'a> Fn(&'a R, usize) -> CellValue<'a> + 'static) -> Self {
        self.value = Some(Rc::new(value));
        self
    }

    pub fn render<V: Viewable>(mut self, render: impl Fn(&R, usize) -> V + 'static) -> Self {
        self.render = Some(Rc::new(move |row, index| render(row, index).into_node()));
        self
    }

    pub fn width(mut self, width: impl IntoProp<Option<StyleValue>>) -> Self {
        self.width = width.into_prop();
        self
    }

    pub fn align(mut self, align: impl IntoProp<Option<String>>) -> Self {
        self.align = align.into_prop();
        self
    }

    pub fn sortable(mut self, sortable: bool) -> Self {
        self.sortable = sortable;
        self
    }

    pub fn searchable(mut self, searchable: bool) -> Self {
        self.searchable = searchable;
        self
    }

    pub fn compare(mut self, compare: impl Fn(&R, &R) -> Ordering + 'static) -> Self {
        self.compare = Some(Rc::new(compare));
        self
    }

    pub fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    pub fn minWidth(mut self, width: impl IntoProp<f64>) -> Self {
        self.min_width = Some(width.into_prop());
        self
    }

    pub fn maxWidth(mut self, width: impl IntoProp<f64>) -> Self {
        self.max_width = Some(width.into_prop());
        self
    }

    pub fn frozen(mut self, edge: impl Into<String>) -> Self {
        self.frozen = Some(edge.into());
        self
    }

    pub fn reorderable(mut self, reorderable: bool) -> Self {
        self.reorderable = reorderable;
        self
    }

    pub fn editable<M>(mut self, editable: impl IntoEditable<R, M>) -> Self {
        self.editable = editable.into_editable();
        self
    }

    pub fn editValue(mut self, value: impl for<'a> Fn(&'a R, usize) -> CellValue<'a> + 'static) -> Self {
        self.edit_value = Some(Rc::new(value));
        self
    }

    pub fn validate(mut self, validate: impl Fn(&CellValue<'static>, &R, usize) -> Option<String> + 'static) -> Self {
        self.validate = Some(Rc::new(validate));
        self
    }

    pub fn editor<V: Viewable>(mut self, editor: impl Fn(DataGridEditor<R>) -> V + 'static) -> Self {
        self.editor = Some(Rc::new(move |edit| editor(edit).into_node()));
        self
    }

    /// `{ ...base }`: every member from `base`.
    pub fn spread(self, base: Self) -> Self {
        base
    }

    /// TSX `gridValue`: the column's value of `row`.
    fn value_of<'a>(&self, row: &'a R, index: usize) -> CellValue<'a>
    where
        R: Record,
    {
        match (&self.value, self.field) {
            (Some(value), _) => value(row, index),
            (None, Some(field)) => field(row),
            (None, None) => row.field(&self.key),
        }
    }

    /// What screen readers and labels call it: its header's text, else its key.
    fn name(&self) -> &str {
        match &self.header {
            ColumnHeader::Text(text) => text,
            ColumnHeader::View(_) => &self.key,
        }
    }

    fn numeric_width(&self) -> Option<f64> {
        self.width.as_ref().and_then(StyleValue::as_f64)
    }
}

impl<R> FromOptions for DataGridColumn<R> {
    type Options = Self;
    fn from_options(options: Self) -> Self {
        options
    }
}

impl<R> OptionsInfo for DataGridColumn<R> {
    const MEMBERS: &'static [PropInfo] = &[
        PropInfo { name: "key", values: &[], members: &[] },
        PropInfo { name: "header", values: &[], members: &[] },
        PropInfo { name: "value", values: &[], members: &[] },
        PropInfo { name: "render", values: &[], members: &[] },
        PropInfo { name: "width", values: &[], members: &[] },
        PropInfo { name: "align", values: &[], members: &[] },
        PropInfo { name: "sortable", values: &[], members: &[] },
        PropInfo { name: "searchable", values: &[], members: &[] },
        PropInfo { name: "compare", values: &[], members: &[] },
        PropInfo { name: "resizable", values: &[], members: &[] },
        PropInfo { name: "minWidth", values: &[], members: &[] },
        PropInfo { name: "maxWidth", values: &[], members: &[] },
        PropInfo { name: "frozen", values: &["\"start\"", "\"end\""], members: &[] },
        PropInfo { name: "reorderable", values: &[], members: &[] },
        PropInfo { name: "editable", values: &[], members: &[] },
        PropInfo { name: "editValue", values: &[], members: &[] },
        PropInfo { name: "validate", values: &[], members: &[] },
        PropInfo { name: "editor", values: &[], members: &[] },
    ];
}

/// What `empty` shows: text or a number (fixed or followed, shown as TSX shows a string), a view
/// built already, or a closure building one again as what it reads changes.
pub enum Empty {
    Text(Prop<String>),
    Node(Node),
    Build(Rc<dyn Fn() -> Node>),
}

pub trait IntoEmpty<M> {
    fn into_empty(self) -> Empty;
}

impl IntoEmpty<Plain> for &str {
    fn into_empty(self) -> Empty {
        Empty::Text(Prop::Static(self.to_string()))
    }
}

impl IntoEmpty<Plain> for String {
    fn into_empty(self) -> Empty {
        Empty::Text(Prop::Static(self))
    }
}

#[doc(hidden)]
pub struct Number;

/// A number, fixed or followed, shown as TSX shows one.
impl<N: IntoProp<Prop<f64>>> IntoEmpty<Number> for N {
    fn into_empty(self) -> Empty {
        Empty::Text(self.into_prop().map(number_text))
    }
}

impl IntoEmpty<FromSignal> for Signal<String> {
    fn into_empty(self) -> Empty {
        Empty::Text(self.into_prop())
    }
}

impl IntoEmpty<FromComputed> for Computed<String> {
    fn into_empty(self) -> Empty {
        Empty::Text(self.into_prop())
    }
}

impl IntoEmpty<()> for Node {
    fn into_empty(self) -> Empty {
        Empty::Node(self)
    }
}

impl<F: FnOnce() -> Node> IntoEmpty<crate::props::markers::Written> for crate::view::Markup<F> {
    fn into_empty(self) -> Empty {
        Empty::Node((self.0)())
    }
}

/// A closure's text, number or view, shown as a fixed one is.
impl<F: Fn() -> V + 'static, V: EmptyValue> IntoEmpty<Reactive> for F {
    fn into_empty(self) -> Empty {
        V::followed(Rc::new(self))
    }
}

/// What a closure given to `empty` may return. A number (`f64`) is not one: such a closure is a
/// reactive number (`IntoEmpty<Number>`), shown the same way.
#[diagnostic::on_unimplemented(message = "`empty` takes a closure returning text, a number or a view (`Node`), not `{Self}`")]
pub trait EmptyValue: Sized {
    fn followed(read: Rc<dyn Fn() -> Self>) -> Empty;
}

impl EmptyValue for String {
    fn followed(read: Rc<dyn Fn() -> Self>) -> Empty {
        Empty::Text(Prop::Dynamic(read))
    }
}

impl EmptyValue for &'static str {
    fn followed(read: Rc<dyn Fn() -> Self>) -> Empty {
        Empty::Text(Prop::Dynamic(Rc::new(move || read().to_string())))
    }
}

impl EmptyValue for i32 {
    fn followed(read: Rc<dyn Fn() -> Self>) -> Empty {
        Empty::Text(Prop::Dynamic(Rc::new(move || read().to_string())))
    }
}

impl EmptyValue for Node {
    fn followed(read: Rc<dyn Fn() -> Self>) -> Empty {
        Empty::Build(read)
    }
}

type KeyFn<R> = Rc<dyn Fn(&R, usize) -> ListKey>;
type OnScroll = Rc<RefCell<dyn FnMut(f64, f64, &'static str)>>;

/// What a DataGrid's builder holds beside its element.
#[doc(hidden)]
pub struct DataGridState<R: 'static> {
    columns: Option<Prop<Vec<DataGridColumn<R>>>>,
    rows: Option<Collection<R>>,
    row_key: Option<KeyFn<R>>,
    height: Option<Prop<f64>>,
    row_height: Option<Prop<f64>>,
    offset: Option<Prop<f64>>,
    overscan: Option<Prop<f64>>,
    sort: Option<Prop<Option<DataGridSort>>>,
    sort_mode: Option<Prop<String>>,
    filter: Option<Prop<String>>,
    filter_mode: Option<Prop<String>>,
    selection_mode: Option<Prop<String>>,
    selected_keys: Option<Prop<Vec<ListKey>>>,
    empty: Option<Empty>,
    on_sort_change: Option<Callback<Option<DataGridSort>>>,
    on_selection_change: Option<Callback<Vec<DataGridKey>>>,
    on_row_activate: Option<Rc<dyn Fn(R, usize)>>,
    on_scroll: Option<OnScroll>,
    on_column_resize: Option<Rc<dyn Fn(String, f64)>>,
    on_column_reorder: Option<Callback<Vec<String>>>,
    on_commit: Option<Callback<DataGridCommit<R>>>,
}

impl<R> Default for DataGridState<R> {
    fn default() -> Self {
        Self {
            columns: None,
            rows: None,
            row_key: None,
            height: None,
            row_height: None,
            offset: None,
            overscan: None,
            sort: None,
            sort_mode: None,
            filter: None,
            filter_mode: None,
            selection_mode: None,
            selected_keys: None,
            empty: None,
            on_sort_change: None,
            on_selection_change: None,
            on_row_activate: None,
            on_scroll: None,
            on_column_resize: None,
            on_column_reorder: None,
            on_commit: None,
        }
    }
}

/// The tag of a grid of `R`s.
#[doc(hidden)]
pub struct DataGridTag<R>(PhantomData<fn() -> R>);

static KIND: Kind = Kind { defaults: Some(|_| Style::new().with(StyleKey::Direction, "column")), ..Kind::block("DataGrid", "column") };

impl<R: Record> Tag for DataGridTag<R> {
    type State = DataGridState<R>;

    fn kind() -> &'static Kind {
        &KIND
    }

    const INFO: &'static TagInfo = &TagInfo {
        name: "DataGrid",
        props: &[ElementProps::<Self>::COMMON, ElementProps::<Self>::BASE, ElementProps::<Self>::ARIA, ElementProps::<Self>::OWN],
    };
}

pub type DataGridProps<R> = ElementProps<DataGridTag<R>>;

/// `rows={[{ id: 1, name: "a" }]}`: object literals of the row type (a `tarve::record!`).
impl<R: Record + FromOptions> Member<{ key("rows") }> for ElementProps<DataGridTag<R>> {
    type Value = Vec<R>;
    type Output = Self;
    fn member(self, rows: Vec<R>) -> Self {
        self.rows(rows)
    }
}

props! {
    impl ElementProps<DataGridTag<R>> where [R: Record] => OWN {
        /// The columns (`[{ key, header, … }]`), at least one, their keys unique.
        {list: DataGridColumn<R>}
        pub fn columns(mut self, columns: impl IntoProp<Prop<Vec<DataGridColumn<R>>>>) -> Self {
            self.state.columns = Some(columns.into_prop());
            self
        }

        /// The rows: a `Vec`, an `Rc<Vec<R>>`, or a signal or computed holding them (read in
        /// place, never copied).
        pub fn rows<M>(mut self, rows: impl IntoCollection<R, M>) -> Self {
            self.state.rows = Some(rows.into_collection());
            self
        }

        /// A row's key (unique): rows, their selection and edits are kept by it.
        pub fn rowKey<K: Into<ListKey>>(mut self, key: impl Fn(&R, usize) -> K + 'static) -> Self {
            self.state.row_key = Some(Rc::new(move |row, index| key(row, index).into()));
            self
        }

        /// Its height (360 px), the header's 38 among it.
        pub fn height(mut self, height: impl IntoProp<Prop<f64>>) -> Self {
            self.state.height = Some(height.into_prop());
            self
        }

        /// Every row's height (40 px).
        pub fn rowHeight(mut self, height: impl IntoProp<Prop<f64>>) -> Self {
            self.state.row_height = Some(height.into_prop());
            self
        }

        /// How far the rows are scrolled (px), kept from `onScroll`.
        pub fn offset(mut self, offset: impl IntoProp<Prop<f64>>) -> Self {
            self.state.offset = Some(offset.into_prop());
            self
        }

        /// Rows mounted beyond each edge of the view (3).
        pub fn overscan(mut self, overscan: impl IntoProp<Prop<f64>>) -> Self {
            self.state.overscan = Some(overscan.into_prop());
            self
        }

        /// The column the rows are sorted by (`{ column, direction }`), a sortable one.
        {object: DataGridSort}
        pub fn sort(mut self, sort: impl IntoProp<Prop<Option<DataGridSort>>>) -> Self {
            self.state.sort = Some(sort.into_prop());
            self
        }

        /// `local` (the default) sorts the rows here; `manual` shows them as the app sorted them.
        ["local", "manual"]
        pub fn sortMode(mut self, mode: impl IntoProp<Prop<String>>) -> Self {
            self.state.sort_mode = Some(mode.into_prop());
            self
        }

        /// Text the rows shown hold in a searchable column (case aside).
        pub fn filter(mut self, filter: impl IntoProp<Prop<String>>) -> Self {
            self.state.filter = Some(filter.into_prop());
            self
        }

        /// `local` (the default) filters the rows here; `manual` shows them as the app gives them.
        ["local", "manual"]
        pub fn filterMode(mut self, mode: impl IntoProp<Prop<String>>) -> Self {
            self.state.filter_mode = Some(mode.into_prop());
            self
        }

        /// `none` (the default), `single` or `multiple` rows selected.
        ["none", "single", "multiple"]
        pub fn selectionMode(mut self, mode: impl IntoProp<Prop<String>>) -> Self {
            self.state.selection_mode = Some(mode.into_prop());
            self
        }

        /// The keys of the rows selected.
        pub fn selectedKeys<K: IntoDataGridKey>(mut self, keys: impl IntoProp<Prop<Vec<K>>>) -> Self {
            self.state.selected_keys = Some(keys.into_prop().map(|keys| keys.into_iter().map(Into::into).collect()));
            self
        }

        /// What shows without rows ("No results.").
        pub fn empty<M>(mut self, empty: impl IntoEmpty<M>) -> Self {
            self.state.empty = Some(empty.into_empty());
            self
        }

        /// A sortable column's header was pressed: the sort it asks for (none after descending).
        pub fn onSortChange(mut self, f: impl Fn(Option<DataGridSort>) + 'static) -> Self {
            self.state.on_sort_change = Some(Callback::new(f));
            self
        }

        /// The keys selected after a press or key changed the selection, in the order shown.
        pub fn onSelectionChange(mut self, f: impl Fn(Vec<DataGridKey>) + 'static) -> Self {
            self.state.on_selection_change = Some(Callback::new(f));
            self
        }

        /// A row was pressed: the row and its index among `rows`.
        pub fn onRowActivate(mut self, f: impl Fn(R, usize) + 'static) -> Self {
            self.state.on_row_activate = Some(Rc::new(f));
            self
        }

        /// The rows scrolled: the offset, the largest offset, and what moved it (`user`, `program`).
        pub fn onScroll(mut self, f: impl FnMut(f64, f64, &'static str) + 'static) -> Self {
            self.state.on_scroll = Some(Rc::new(RefCell::new(f)));
            self
        }

        /// A resizable column's new width, rounded to a pixel within its `minWidth` and `maxWidth`.
        pub fn onColumnResize(mut self, f: impl Fn(String, f64) + 'static) -> Self {
            self.state.on_column_resize = Some(Rc::new(f));
            self
        }

        /// Every column's key in its new order, after a reorderable one moved.
        pub fn onColumnReorder(mut self, f: impl Fn(Vec<String>) + 'static) -> Self {
            self.state.on_column_reorder = Some(Callback::new(f));
            self
        }

        /// An editable column's cell committed a value `validate` took.
        pub fn onCommit(mut self, f: impl Fn(DataGridCommit<R>) + 'static) -> Self {
            self.state.on_commit = Some(Callback::new(f));
            self
        }

        /// Its rows are its data's: children go nowhere, as in TSX.
        pub fn children<V: Viewable>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

const HEADER_HEIGHT: f64 = 38.0;
/// What `empty` shows when not given.
const NO_RESULTS: &str = "No results.";
/// The narrowest a resize takes a column, and a column without a numeric width in a grid that
/// scrolls sideways.
const DEFAULT_MIN_WIDTH: f64 = 48.0;
/// How far Ctrl/Option with Left or Right resizes a column.
const RESIZE_STEP: f64 = 10.0;
/// How wide a column's resize handle takes presses, centred on its end edge.
const RESIZE_HIT: f64 = 8.0;
const TRANSPARENT: &str = "#00000000";

/// A key's hash: "5" and 5 apart, 0 and -0 the same (TSX's `${typeof key}:${String(key)}`).
fn key_hash(key: &ListKey) -> u64 {
    let mut hasher = FxHasher::default();
    match key {
        ListKey::Number(number) => {
            0u8.hash(&mut hasher);
            let number = if *number == 0.0 { 0.0 } else if number.is_nan() { f64::NAN } else { *number };
            number.to_bits().hash(&mut hasher);
        }
        ListKey::Text(text) => {
            1u8.hash(&mut hasher);
            text.hash(&mut hasher);
        }
    }
    hasher.finish()
}

fn same_key(a: &ListKey, b: &ListKey) -> bool {
    match (a, b) {
        (ListKey::Number(a), ListKey::Number(b)) => a == b || (a.is_nan() && b.is_nan()),
        (ListKey::Text(a), ListKey::Text(b)) => a == b,
        _ => false,
    }
}

fn key_text(key: &ListKey) -> String {
    match key {
        ListKey::Number(number) => number_text(*number),
        ListKey::Text(text) => text.clone(),
    }
}

/// A cell's id after `{base}-cell-`.
fn cell_name(key: &ListKey, column: &str) -> String {
    format!("{}-{column}", key_text(key))
}

/// A computation's value compared by identity: each run is a change.
struct Fresh<T>(Rc<T>);

impl<T> Clone for Fresh<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> PartialEq for Fresh<T> {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// Where each row is by its key, and each row's key hash (rebuilt only as the rows change).
#[derive(Default)]
struct Index {
    source: FxHashMap<u64, u32>,
    /// Rows whose key hash another key had first: found by their key.
    collided: Vec<(ListKey, u32)>,
    hashes: Vec<u64>,
}

impl Index {
    fn build<R>(rows: &[R], row_key: &KeyFn<R>) -> Self {
        let mut index = Self { source: FxHashMap::default(), collided: Vec::new(), hashes: Vec::with_capacity(rows.len()) };
        index.source.reserve(rows.len());
        for (at, row) in rows.iter().enumerate() {
            let key = row_key(row, at);
            let hash = key_hash(&key);
            index.hashes.push(hash);
            match index.source.get(&hash) {
                None => {
                    index.source.insert(hash, at as u32);
                }
                Some(&first) => {
                    let unique = !same_key(&row_key(&rows[first as usize], first as usize), &key)
                        && !index.collided.iter().any(|(known, _)| same_key(known, &key));
                    assert!(unique, "tarve: DataGrid row keys must be unique: {}", key_text(&key));
                    index.collided.push((key, at as u32));
                }
            }
        }
        index
    }

    /// The index among `rows` of the row whose key is `key`.
    fn find<R>(&self, key: &ListKey, hash: u64, rows: &[R], row_key: &KeyFn<R>) -> Option<usize> {
        if let Some(&at) = self.source.get(&hash) {
            let at = at as usize;
            if at < rows.len() && same_key(&row_key(&rows[at], at), key) {
                return Some(at);
            }
        }
        self.collided.iter().find(|(known, _)| same_key(known, key)).map(|(_, at)| *at as usize)
    }
}

/// The rows shown, in order (indices among `rows`), and where each row shows.
#[derive(Default)]
struct Order {
    rows: Vec<u32>,
    /// By index among `rows`: its place among those shown, or `u32::MAX`.
    place: Vec<u32>,
}

impl Order {
    fn place_of(&self, source: usize) -> Option<usize> {
        self.place.get(source).filter(|&&at| at != u32::MAX).map(|&at| at as usize)
    }
}

/// The keys selected, as given and as hashes.
#[derive(Default)]
struct Chosen {
    keys: Vec<ListKey>,
    hashes: FxHashSet<u64>,
}

/// Text for sorting: lower case, without diacritics, digits read as numbers (TSX's collator with
/// `numeric` and `sensitivity: "base"`).
fn collate(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let run = |chars: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut digits = String::new();
                    while let Some(c) = chars.peek().copied().filter(char::is_ascii_digit) {
                        digits.push(c);
                        chars.next();
                    }
                    digits
                };
                let (x, y) = (run(&mut a), run(&mut b));
                let (x, y) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
                match x.len().cmp(&y.len()).then_with(|| x.cmp(y)) {
                    Ordering::Equal => {}
                    other => return other,
                }
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(&y);
                }
                a.next();
                b.next();
            }
        }
    }
}

/// A value as sorting reads it, its text folded once.
enum SortValue {
    None,
    Number(f64),
    Bool(bool),
    Text(String),
}

impl SortValue {
    fn of(value: CellValue<'_>) -> Self {
        match value {
            CellValue::None => Self::None,
            CellValue::Number(number) => Self::Number(number),
            CellValue::Bool(flag) => Self::Bool(flag),
            text => Self::Text(crate::typeahead::fold_name(&text.text())),
        }
    }

    fn folded(&self) -> Cow<'_, str> {
        match self {
            Self::None => Cow::Borrowed(""),
            Self::Number(number) => Cow::Owned(crate::typeahead::fold_name(&number_text(*number))),
            Self::Bool(flag) => Cow::Borrowed(if *flag { "true" } else { "false" }),
            Self::Text(folded) => Cow::Borrowed(folded),
        }
    }
}

/// TSX `compareGridValues`: none first, numbers and flags by value, the rest as text.
fn compare_values(a: &SortValue, b: &SortValue) -> Ordering {
    match (a, b) {
        (SortValue::None, SortValue::None) => Ordering::Equal,
        (SortValue::None, _) => Ordering::Less,
        (_, SortValue::None) => Ordering::Greater,
        (SortValue::Number(a), SortValue::Number(b)) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
        (SortValue::Bool(a), SortValue::Bool(b)) => a.cmp(b),
        _ => collate(&a.folded(), &b.folded()),
    }
}

/// Whether `text` holds `needle` (lower case already), case aside.
fn holds(text: &str, needle: &str) -> bool {
    if text.is_ascii() && needle.is_ascii() {
        let (text, needle) = (text.as_bytes(), needle.as_bytes());
        return needle.is_empty() || text.windows(needle.len()).any(|window| window.eq_ignore_ascii_case(needle));
    }
    text.to_lowercase().contains(needle)
}

/// Scrolls item `index` of a fixed-height list of `count` into view as focus would (TSX
/// `revealFixedItem`): the least that shows it below the header. Returns that offset.
fn reveal_fixed_item(count: usize, index: usize, item_height: f64, height: f64, offset: f64, header_height: f64, on_scroll: Option<&OnScroll>) -> f64 {
    let total = header_height + count as f64 * item_height;
    let scroll = offset.min((total - height).max(0.0));
    let top = index as f64 * item_height;
    let next = scroll.max(header_height + top + item_height - height).min(top);
    if next != scroll
        && let Some(on_scroll) = on_scroll
    {
        (on_scroll.borrow_mut())(next, (total - height).max(0.0), "program");
    }
    next
}

/// Screen readers speak `text`.
fn say(text: String, assertive: bool) {
    crate::app::send_own(Command::Announce { text, politeness: assertive.then(|| "assertive".to_string()) });
}

fn focus(id: String) {
    crate::app::send_own(Command::Focus { id, prevent_scroll: false });
}

/// `key` as a left-to-right grid takes it: right to left, Left and Right swap.
fn mirrored_key(key: &str, rtl: bool) -> Cow<'_, str> {
    if !rtl {
        return Cow::Borrowed(key);
    }
    if let Some(rest) = key.strip_suffix("Left") {
        return Cow::Owned(format!("{rest}Right"));
    }
    if let Some(rest) = key.strip_suffix("Right") {
        return Cow::Owned(format!("{rest}Left"));
    }
    Cow::Borrowed(key)
}

fn sides(left: Option<f64>, right: Option<f64>, top: Option<f64>, bottom: Option<f64>) -> StyleValue {
    StyleValue::Sides(Shared::new(Sides { left: left.map(Into::into), right: right.map(Into::into), top: top.map(Into::into), bottom: bottom.map(Into::into) }))
}

fn cell_padding() -> StyleValue {
    sides(Some(10.0), Some(10.0), None, None)
}

fn header_text(text: &str) -> Node {
    let text = text.to_string();
    create(Text, move |p| p.size(12).weight(600).color("var(--muted-foreground)").children(move || text))
}

fn header_content(header: &ColumnHeader) -> Node {
    match header {
        ColumnHeader::Text(text) => header_text(text),
        ColumnHeader::View(build) => build(),
    }
}

/// The arrow of the column the rows are sorted by.
fn sort_arrow(column: String, sort: Rc<dyn Fn() -> Option<DataGridSort>>) -> impl Fn() -> Option<Node> + 'static {
    move || {
        let sort = sort().filter(|sort| sort.column == column)?;
        let arrow = if sort.ascending() { "↑" } else { "↓" };
        Some(create(Text, move |p| p.size(11).color("var(--muted-foreground)").children(move || arrow)))
    }
}

/// The sort a press on a sortable column's header asks for.
fn next_sort(sort: Option<DataGridSort>, column: &str) -> Option<DataGridSort> {
    match sort.filter(|sort| sort.column == column) {
        None => Some(DataGridSort::new(column, "asc")),
        Some(sort) if sort.ascending() => Some(DataGridSort::new(column, "desc")),
        Some(_) => None,
    }
}

fn sort_direction(sort: Option<DataGridSort>, column: &str) -> String {
    match sort.filter(|sort| sort.column == column) {
        Some(sort) if sort.ascending() => "ascending".into(),
        Some(_) => "descending".into(),
        None => String::new(),
    }
}

/// The selection a grid has: none, one row or several.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Selecting {
    None,
    Single,
    Multiple,
}

impl Selecting {
    fn of(mode: &str) -> Self {
        match mode {
            "none" => Self::None,
            "single" => Self::Single,
            "multiple" => Self::Multiple,
            other => panic!("tarve: Unsupported DataGrid selectionMode: {other}"),
        }
    }
}

const SIZES: &str = "tarve: DataGrid requires positive height/rowHeight, nonnegative offset and integer overscan";

fn positive(value: f64) -> f64 {
    assert!(value.is_finite() && value > 0.0, "{SIZES}");
    value
}

fn whole(value: f64) -> f64 {
    assert!(value.is_finite() && value >= 0.0 && value.fract() == 0.0, "{SIZES}");
    value
}

/// An open edit: its cell, where its row last showed (`row`, among `order`) and its column's place,
/// the value and what `validate` said.
#[derive(Clone, PartialEq)]
struct Edit {
    key: ListKey,
    hash: u64,
    column: String,
    row: usize,
    at: usize,
    order: Fresh<Order>,
    index: Fresh<Index>,
    value: CellValue<'static>,
    error: Option<String>,
}

/// The edge being dragged: its column, its width as the drag began, where it began and the last
/// width asked.
struct Resize {
    column: String,
    width: f64,
    x: f64,
    last: f64,
}

/// What a grid keeps for as long as it lives, shared by its parts. Its props are read where they
/// are used: one that changes updates what depends on it, in place.
struct Grid<R: 'static> {
    ids: Rc<PartIds>,
    rtl: Prop<bool>,
    rows: Collection<R>,
    row_key: KeyFn<R>,
    /// The columns as the app gives them.
    columns: Computed<Fresh<Vec<DataGridColumn<R>>>>,
    /// What the columns make of the grid: fixed for fixed columns and direction.
    layout: Prop<Rc<Layout<R>>>,
    /// The keys of the columns shown, in the order they show.
    keys: Prop<Vec<String>>,
    index: Computed<Fresh<Index>>,
    order: Computed<Fresh<Order>>,
    chosen: Computed<Fresh<Chosen>>,
    height: Prop<f64>,
    row_height: Prop<f64>,
    overscan: Prop<f64>,
    selecting: Prop<Selecting>,
    sort: Rc<dyn Fn() -> Option<DataGridSort>>,
    offset: Rc<dyn Fn() -> f64>,
    on_sort_change: Option<Callback<Option<DataGridSort>>>,
    on_selection_change: Option<Callback<Vec<DataGridKey>>>,
    on_row_activate: Option<Rc<dyn Fn(R, usize)>>,
    on_scroll: Option<OnScroll>,
    on_column_resize: Option<Rc<dyn Fn(String, f64)>>,
    on_column_reorder: Option<Callback<Vec<String>>>,
    on_commit: Option<Callback<DataGridCommit<R>>>,
    anchor: RefCell<Option<ListKey>>,
    edit: Signal<Option<Edit>>,
    /// A header dragged over another: its column and the id it is over.
    drag: Signal<Option<(String, Option<String>)>>,
    resize: RefCell<Option<Resize>>,
    /// The last type-ahead text typed on a cell.
    typed: RefCell<Option<String>>,
    /// The cells built (cell focus), by id: their row's key and hash, and their column's key.
    cells: RefCell<FxHashMap<String, (ListKey, u64, String)>>,
    /// The cells' styles made of one layout, by column, kind of cell (`CellKind`), row selected
    /// and cell raised: every cell showing one holds the same style.
    cell_looks: RefCell<CellLooks<R>>,
    /// The rows in view that take focus themselves, by element, and what their control and look
    /// were made of: one effect over them all rewrites those that change (`follow_shown`).
    shown_rows: RefCell<FxHashMap<dom::Key, (RowAt, RowLook)>>,
    /// The cells in view showing their value's text, by text piece: their row and column.
    shown_texts: RefCell<FxHashMap<dom::Key, (RowAt, String)>>,
}

/// What a row's control and look are made of: its index among the rows, whether it is selected,
/// whether the grid selects, and the row height.
#[derive(Clone, Copy, PartialEq)]
struct RowLook {
    source: Option<usize>,
    selected: bool,
    selectable: bool,
    height: f64,
}

type CellLooks<R> = (Option<Rc<Layout<R>>>, FxHashMap<(String, CellKind, bool, bool), Style>);

/// What a cell's style is made for: a plain grid's cell, or a featured grid's, focusable or not.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum CellKind {
    Simple,
    Body,
    Focusable,
}

/// A row in view: its key and its key's hash.
#[derive(Clone)]
struct RowAt {
    key: ListKey,
    hash: u64,
}

impl<R: Record> Grid<R> {
    /// The layout now (tracked by the running computation, as the props below are).
    fn layout(&self) -> Rc<Layout<R>> {
        self.layout.get()
    }

    /// The style of a cell of column `key` made of `layout` (`make`), shared by every cell showing it.
    fn cell_look(&self, layout: &Rc<Layout<R>>, key: &str, kind: CellKind, selected: bool, raised: bool, make: impl FnOnce() -> Style) -> Style {
        let mut looks = self.cell_looks.borrow_mut();
        if !looks.0.as_ref().is_some_and(|made| Rc::ptr_eq(made, layout)) {
            *looks = (Some(layout.clone()), FxHashMap::default());
        }
        looks.1.entry((key.to_string(), kind, selected, raised)).or_insert_with(make).clone()
    }

    fn rtl(&self) -> bool {
        self.rtl.get()
    }

    fn row_height(&self) -> f64 {
        self.row_height.get()
    }

    fn selecting(&self) -> Selecting {
        self.selecting.get()
    }

    /// The rows' height under the header.
    fn body_height(&self) -> f64 {
        let row_height = self.row_height();
        row_height.max(self.height.get() - HEADER_HEIGHT)
    }

    fn body_height_prop(&self) -> Prop<f64> {
        self.height.clone().zip(self.row_height.clone()).map(|(height, row_height)| row_height.max(height - HEADER_HEIGHT))
    }

    /// The list's viewport: the rows', and the header's in it in a grid that scrolls sideways.
    fn list_height(&self, layout: &Layout<R>) -> f64 {
        self.body_height() + layout.header_height()
    }

    /// How many rows Page Up and Page Down move.
    fn page(&self) -> usize {
        ((self.body_height() / self.row_height()).floor() as usize).max(1)
    }

    /// The offset the list shows: `offset`, within how far its rows scroll.
    fn scrolled(&self, layout: &Layout<R>) -> f64 {
        let offset = untrack(|| (self.offset)());
        offset.min((layout.header_height() + self.count() as f64 * self.row_height() - self.list_height(layout)).max(0.0))
    }

    fn reveal(&self, layout: &Layout<R>, index: usize) -> f64 {
        untrack(|| reveal_fixed_item(self.count(), index, self.row_height(), self.list_height(layout), (self.offset)(), layout.header_height(), self.on_scroll.as_ref()))
    }

    /// What `read` takes of the layout: fixed with a fixed layout; else followed, what reads it
    /// running again only as that changes.
    fn follow<T: Clone + PartialEq + 'static>(&self, read: impl Fn(&Layout<R>) -> T + 'static) -> Prop<T> {
        match &self.layout {
            Prop::Static(layout) => Prop::Static(read(layout)),
            Prop::Dynamic(layout) => {
                let layout = layout.clone();
                let value = computed(move || read(&layout()));
                Prop::Dynamic(Rc::new(move || value.get()))
            }
        }
    }

    fn row_id(&self, key: &ListKey) -> String {
        format!("{}-row-{}", self.ids.base(), key_text(key))
    }

    fn cell_id(&self, key: &ListKey, column: &str) -> String {
        format!("{}-cell-{}", self.ids.base(), cell_name(key, column))
    }

    fn head_id(&self, column: &str) -> String {
        format!("{}-head-{column}", self.ids.base())
    }

    fn editor_id(&self) -> String {
        format!("{}-editor", self.ids.base())
    }

    /// The part `{base}{suffix}`, following the grid's id.
    fn part(&self, suffix: String) -> Prop<String> {
        self.ids.part(move |base| format!("{base}{suffix}"))
    }

    /// The cell a press or key targets, by its id.
    fn cell_at(&self, target: &str) -> Option<(ListKey, u64, String)> {
        let name = target.strip_prefix(&*self.ids.base())?.strip_prefix("-cell-")?;
        self.cells.borrow().get(name).cloned()
    }

    fn count(&self) -> usize {
        self.order.with_untracked(|order| order.0.rows.len())
    }

    /// The row with `key` now: its index among `rows` (tracked by the running computation).
    fn source(&self, row: &RowAt) -> Option<usize> {
        self.index.with(|index| self.rows.with(|rows| index.0.find(&row.key, row.hash, rows, &self.row_key)))
    }

    fn place(&self, row: &RowAt) -> Option<usize> {
        let source = self.source(row)?;
        self.order.with(|order| order.0.place_of(source))
    }

    /// The row shown at `place`.
    fn row_at(&self, place: usize) -> Option<RowAt> {
        untrack(|| {
            let source = self.order.with(|order| order.0.rows.get(place).copied())? as usize;
            let key = self.rows.with(|rows| rows.get(source).map(|row| (self.row_key)(row, source)))?;
            let hash = key_hash(&key);
            Some(RowAt { key, hash })
        })
    }

    /// A clone of the row with `key`, and its index.
    fn row_data(&self, row: &RowAt) -> Option<(R, usize)> {
        untrack(|| {
            let source = self.source(row)?;
            self.rows.with(|rows| rows.get(source).cloned()).map(|data| (data, source))
        })
    }

    fn is_selected(&self, hash: u64) -> bool {
        self.chosen.with(|chosen| chosen.0.hashes.contains(&hash))
    }

    /// A press or key on a row changed the selection (TSX `select`).
    fn select(&self, row: &RowAt, gesture: SelectionGesture) {
        let keys = match untrack(|| self.selecting()) {
            Selecting::None => return,
            Selecting::Single => {
                if untrack(|| self.is_selected(row.hash)) { Vec::new() } else { vec![row.key.clone()] }
            }
            Selecting::Multiple => {
                let (keys, anchor) = untrack(|| {
                    let order = self.order.get().0;
                    let index = self.index.get().0;
                    let chosen = self.chosen.get().0;
                    let anchor = self.anchor.borrow().clone();
                    self.rows.with(|rows| {
                        next_selection(
                            order.rows.len(),
                            |place| {
                                let source = order.rows[place] as usize;
                                (self.row_key)(&rows[source], source)
                            },
                            |key| index.find(key, key_hash(key), rows, &self.row_key).and_then(|source| order.place_of(source)),
                            &chosen.keys,
                            anchor.as_ref(),
                            &row.key,
                            gesture,
                        )
                    })
                });
                *self.anchor.borrow_mut() = Some(anchor);
                keys
            }
        };
        if let Some(on_selection_change) = &self.on_selection_change {
            on_selection_change.call(keys);
        }
    }

    /// A press on a row: it is selected as the gesture says, then activated.
    fn press(&self, row: &RowAt, event: &PointerDetails) {
        self.select(row, click_gesture(event));
        if let (Some(on_row_activate), Some((data, source))) = (&self.on_row_activate, self.row_data(row)) {
            on_row_activate(data, source);
        }
    }

    fn sort_by(&self, column: &str) {
        if let Some(on_sort_change) = &self.on_sort_change {
            on_sort_change.call(next_sort(untrack(|| (self.sort)()), column));
        }
    }
}

/// What a grid's columns make of it: the order they show in, where frozen ones stick, its width
/// and what its rows hold.
struct Layout<R: 'static> {
    columns: Vec<DataGridColumn<R>>,
    /// The frozen columns' side (`left`/`right`), inset and the side a border parts them by.
    stuck: FxHashMap<String, (&'static str, f64, Option<&'static str>)>,
    content_width: f64,
    wide: bool,
    cell_focus: bool,
    reordering: bool,
}

impl<R: Record> Layout<R> {
    fn new(columns: &[DataGridColumn<R>], rtl: bool) -> Self {
        let wide = columns.iter().any(|column| column.frozen.is_some() || column.resizable);
        let cell_focus = columns.iter().any(|column| column.editable.any());
        let reordering = columns.iter().any(|column| column.reorderable);
        let featured = wide || cell_focus || reordering;
        // Frozen columns show first and last, each group in the order `columns` gives.
        let shown: Vec<DataGridColumn<R>> = if featured {
            let frozen = |edge: Option<&'static str>| columns.iter().filter(move |column| column.frozen.as_deref() == edge).cloned();
            frozen(Some("start")).chain(frozen(None)).chain(frozen(Some("end"))).collect()
        } else {
            columns.to_vec()
        };
        let (start_side, end_side) = if rtl { ("right", "left") } else { ("left", "right") };
        let mut stuck = FxHashMap::default();
        let mut inset = 0.0;
        for (at, column) in shown.iter().enumerate().take_while(|(_, column)| column.frozen.as_deref() == Some("start")) {
            let last = shown.get(at + 1).is_none_or(|next| next.frozen.as_deref() != Some("start"));
            stuck.insert(column.key.clone(), (start_side, inset, last.then_some(end_side)));
            inset += column.numeric_width().unwrap_or_default();
        }
        inset = 0.0;
        for (at, column) in shown.iter().enumerate().rev().take_while(|(_, column)| column.frozen.as_deref() == Some("end")) {
            let last = at == 0 || shown[at - 1].frozen.as_deref() != Some("end");
            stuck.insert(column.key.clone(), (end_side, inset, last.then_some(start_side)));
            inset += column.numeric_width().unwrap_or_default();
        }
        let content_width = shown.iter().map(|column| column.numeric_width().unwrap_or(column.min_width.unwrap_or(DEFAULT_MIN_WIDTH))).sum();
        Self { columns: shown, stuck, content_width, wide, cell_focus, reordering }
    }

    fn featured(&self) -> bool {
        self.wide || self.cell_focus || self.reordering
    }

    /// The header's height in the list: a grid that scrolls sideways holds it there.
    fn header_height(&self) -> f64 {
        if self.wide { HEADER_HEIGHT } else { 0.0 }
    }

    /// Where the column with `key` shows.
    fn at(&self, key: &str) -> Option<usize> {
        self.columns.iter().position(|column| column.key == key)
    }

    fn column(&self, key: &str) -> Option<&DataGridColumn<R>> {
        self.columns.iter().find(|column| column.key == key)
    }

    /// A column's width keys (TSX `sizeOf`).
    fn size_of(&self, column: &DataGridColumn<R>, style: Style) -> Style {
        let flex = column.width.is_none();
        let style = match &column.width {
            Some(width) => style.with(StyleKey::Width, width.clone()),
            None => style,
        };
        if !self.wide {
            let style = if flex { style.with(StyleKey::Flex, 1) } else { style };
            return style.with(StyleKey::MinWidth, 0);
        }
        if column.numeric_width().is_some() {
            return style.with(StyleKey::Shrink, 0).with(StyleKey::MinWidth, 0);
        }
        let style = if flex { style.with(StyleKey::Flex, 1) } else { style };
        style.with(StyleKey::MinWidth, column.min_width.unwrap_or(DEFAULT_MIN_WIDTH))
    }

    /// A frozen cell's sticking keys: opaque, so what scrolls under it does not show through.
    fn pinned(&self, column: &DataGridColumn<R>, background: StyleValue, z_index: Option<f64>, mut style: Style) -> Style {
        let Some(&(side, inset, edge)) = self.stuck.get(&column.key) else {
            return style;
        };
        style.set(StyleKey::Position, "sticky");
        style.set(if side == "left" { StyleKey::Left } else { StyleKey::Right }, inset);
        style.set(StyleKey::Background, background);
        if let Some(edge) = edge {
            let width = if edge == "left" { sides(Some(1.0), None, None, None) } else { sides(None, Some(1.0), None, None) };
            style.set(StyleKey::BorderWidth, width);
            style.set(StyleKey::BorderColor, ThemeColor::Border);
        }
        if let Some(z_index) = z_index {
            style.set(StyleKey::ZIndex, z_index);
        }
        style
    }

    fn header_focus(&self, column: &DataGridColumn<R>) -> bool {
        self.cell_focus || column.sortable || column.reorderable || column.resizable
    }
}

/// How the header and rows are built: plain, or with column features, the header then in the list
/// (`wide`: it scrolls sideways) and the cells taking focus (`cell_focus`).
#[derive(Clone, Copy, Default, PartialEq)]
struct Mode {
    featured: bool,
    wide: bool,
    cell_focus: bool,
}

/// A column's header, compared as text or by the closure building it.
#[derive(Clone)]
struct Label(Option<ColumnHeader>);

impl PartialEq for Label {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(ColumnHeader::Text(a)), Some(ColumnHeader::Text(b))) => a == b,
            (Some(ColumnHeader::View(a)), Some(ColumnHeader::View(b))) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
}

/// A column's `render`, compared by identity.
struct Render<R>(Option<RenderFn<R>>);

impl<R> Clone for Render<R> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<R> PartialEq for Render<R> {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
}

/// The columns as TSX checks them.
fn validate_columns<R>(columns: &[DataGridColumn<R>]) {
    assert!(!columns.is_empty(), "tarve: DataGrid requires at least one column");
    let keys: FxHashSet<&str> = columns.iter().map(|column| column.key.as_str()).collect();
    assert!(keys.len() == columns.len(), "tarve: DataGrid column keys must be unique");
    for column in columns {
        if column.frozen.is_some() || column.resizable {
            assert!(
                column.frozen.as_deref().is_none_or(|edge| edge == "start" || edge == "end"),
                "tarve: DataGrid column {}: frozen must be \"start\" or \"end\"",
                column.key
            );
            assert!(
                column.numeric_width().is_some_and(|width| width.is_finite() && width >= 0.0),
                "tarve: DataGrid column {}: a frozen or resizable column needs a numeric width",
                column.key
            );
        }
        if column.min_width.is_some() || column.max_width.is_some() {
            let (min, max) = (column.min_width.unwrap_or(0.0), column.max_width.unwrap_or(f64::INFINITY));
            assert!(
                min.is_finite() && min >= 0.0 && !max.is_nan() && max >= min,
                "tarve: DataGrid column {}: minWidth and maxWidth must be nonnegative, the min no wider",
                column.key
            );
        }
    }
}

/// The rows and columns a grid of focusable cells tells screen readers it has (TSX's `aria: {
/// ...props.aria, rowCount, colCount }`), over the app's `aria`, which stays its own.
static COUNTS: AttrDef = AttrDef {
    name: "gridCounts",
    apply: |value, node| {
        if let Some(&(rows, columns)) = value.get::<(usize, usize)>() {
            let aria = node.extra_mut().aria.get_or_insert_with(Default::default);
            aria.row_count = Some(rows as f64);
            aria.col_count = Some(columns as f64);
        }
    },
};

#[allow(non_snake_case)]
pub fn DataGrid<R: Record>(props: DataGridProps<R>) -> Node {
    let selecting: Prop<Selecting> = Prop::given_or(props.state.selection_mode.clone(), "none".to_string()).map(|mode| Selecting::of(&mode));
    let control = selecting.clone().map(|selecting| {
        let mut control = ControlProps::new("grid").orientation("vertical").label("Data grid");
        control.multiselectable = selecting == Selecting::Multiple;
        control
    });
    let props = props.control(control);
    props.render(move |root, state| {
        let DataGridState {
            columns,
            rows,
            row_key,
            height,
            row_height,
            offset,
            overscan,
            sort,
            sort_mode,
            filter,
            filter_mode,
            selection_mode: _,
            selected_keys,
            empty,
            on_sort_change,
            on_selection_change,
            on_row_activate,
            on_scroll,
            on_column_resize,
            on_column_reorder,
            on_commit,
        } = state;
        let height = Prop::given_or(height, 360.0);
        let row_height = Prop::given_or(row_height, 40.0).map(positive);
        let overscan = Prop::given_or(overscan, 3.0).map(whole);
        let manual_sort = Prop::given_or(sort_mode, "local".to_string()).map(|mode| mode == "manual");
        let manual_filter = Prop::given_or(filter_mode, "local".to_string()).map(|mode| mode == "manual");
        let offset = Prop::given_or(offset, 0.0);
        let offset: Rc<dyn Fn() -> f64> = match offset {
            Prop::Static(offset) => Rc::new(move || offset),
            Prop::Dynamic(read) => read,
        };
        untrack(|| {
            positive(height.get());
            row_height.get();
            overscan.get();
            assert!(offset() >= 0.0, "{SIZES}");
        });
        let ids = PartIds::of(root.key());
        // Its own `textDirection`, followed, else the direction around it.
        let around = crate::state::direction(None) == Direction::Rtl;
        let rtl: Prop<bool> = root.watched(|el| el.text_direction()).map(move |own| own.map_or(around, |name| Direction::from_name(&name) == Direction::Rtl));
        let row_key = row_key.unwrap_or_else(|| panic!("tarve: DataGrid needs rowKey"));
        let rows = rows.unwrap_or_default();
        let columns = Prop::given_or(columns, Vec::new());
        let fixed = !columns.is_dynamic() && !rtl.is_dynamic();
        let columns: Computed<Fresh<Vec<DataGridColumn<R>>>> = computed(move || {
            let columns = columns.get();
            validate_columns(&columns);
            Fresh(Rc::new(columns))
        });
        let (layout, keys): (Prop<Rc<Layout<R>>>, Prop<Vec<String>>) = if fixed {
            let layout = Rc::new(Layout::new(&columns.get_untracked().0, untrack(|| rtl.get())));
            let keys = layout.columns.iter().map(|column| column.key.clone()).collect();
            (Prop::Static(layout), Prop::Static(keys))
        } else {
            let rtl = rtl.clone();
            let layout = computed(move || Fresh(Rc::new(Layout::new(&columns.get().0, rtl.get()))));
            let keys = computed(move || layout.with(|layout| layout.0.columns.iter().map(|column| column.key.clone()).collect::<Vec<String>>()));
            (Prop::Dynamic(Rc::new(move || layout.get().0)), Prop::Dynamic(Rc::new(move || keys.get())))
        };
        let sort: Rc<dyn Fn() -> Option<DataGridSort>> = match Prop::given_or(sort, None) {
            Prop::Static(sort) => Rc::new(move || sort.clone()),
            Prop::Dynamic(read) => read,
        };
        let filter = Prop::given_or(filter, String::new());
        let selected_keys = Prop::given_or(selected_keys, Vec::new());

        let index: Computed<Fresh<Index>> = {
            let (rows, row_key) = (rows.clone(), row_key.clone());
            computed(move || Fresh(Rc::new(rows.with(|rows| Index::build(rows, &row_key)))))
        };
        let order: Computed<Fresh<Order>> = {
            let rows = rows.clone();
            let sort = sort.clone();
            computed(move || {
                let columns = columns.get().0;
                let sort = sort();
                if let Some(sort) = &sort {
                    assert!(columns.iter().any(|column| column.key == sort.column && column.sortable), "tarve: DataGrid sort must reference a sortable column");
                }
                let needle = filter.get().trim().to_lowercase();
                index.with(|_| ());
                let order = rows.with(|rows| {
                    let mut shown: Vec<u32> = (0..rows.len() as u32).collect();
                    if !needle.is_empty() && !manual_filter.get() {
                        let searchable: Vec<&DataGridColumn<R>> = columns.iter().filter(|column| column.searchable).collect();
                        shown.retain(|&at| {
                            let row = &rows[at as usize];
                            searchable.iter().any(|column| holds(&column.value_of(row, at as usize).text(), &needle))
                        });
                    }
                    if let Some(sort) = sort.filter(|_| !manual_sort.get()) {
                        let column = columns.iter().find(|column| column.key == sort.column).expect("checked above");
                        let descending = !sort.ascending();
                        let flip = |ordering: Ordering| if descending { ordering.reverse() } else { ordering };
                        match &column.compare {
                            Some(compare) => shown.sort_by(|a, b| flip(compare(&rows[*a as usize], &rows[*b as usize]))),
                            None => {
                                let values: Vec<SortValue> = shown.iter().map(|&at| SortValue::of(column.value_of(&rows[at as usize], at as usize))).collect();
                                let mut places: Vec<u32> = (0..shown.len() as u32).collect();
                                places.sort_by(|a, b| flip(compare_values(&values[*a as usize], &values[*b as usize])));
                                shown = places.into_iter().map(|place| shown[place as usize]).collect();
                            }
                        }
                    }
                    let mut place = vec![u32::MAX; rows.len()];
                    for (at, &source) in shown.iter().enumerate() {
                        place[source as usize] = at as u32;
                    }
                    Order { rows: shown, place }
                });
                Fresh(Rc::new(order))
            })
        };
        let chosen: Computed<Fresh<Chosen>> = computed(move || {
            let keys = selected_keys.get();
            let hashes: FxHashSet<u64> = keys.iter().map(key_hash).collect();
            assert!(hashes.len() == keys.len(), "tarve: DataGrid selectedKeys must be unique");
            Fresh(Rc::new(Chosen { keys, hashes }))
        });

        let grid = Rc::new(Grid {
            ids,
            rtl,
            rows,
            row_key,
            columns,
            layout,
            keys,
            index,
            order,
            chosen,
            height: height.clone().map(positive),
            row_height,
            overscan,
            selecting,
            sort,
            offset,
            on_sort_change,
            on_selection_change,
            on_row_activate,
            on_scroll,
            on_column_resize,
            on_column_reorder,
            on_commit,
            anchor: RefCell::new(None),
            cell_looks: RefCell::default(),
            shown_rows: RefCell::default(),
            shown_texts: RefCell::default(),
            edit: signal(None),
            drag: signal(None),
            resize: RefCell::new(None),
            typed: RefCell::new(None),
            cells: RefCell::new(FxHashMap::default()),
        });

        root.style_key(StyleKey::Width, Prop::Static("100%"));
        root.style_key(StyleKey::Height, height);
        root.style_key(StyleKey::BorderWidth, Prop::Static(1));
        root.style_key(StyleKey::BorderColor, Prop::Static(StyleValue::from(ThemeColor::Border)));
        root.style_key(StyleKey::Radius, Prop::Static(tokens::RADIUS_MD));
        root.style_key(StyleKey::Background, Prop::Static(StyleValue::from(ThemeColor::Card)));
        {
            let grid = grid.clone();
            root.attr(
                &COUNTS,
                Prop::Dynamic(Rc::new(move || {
                    let layout = grid.layout();
                    if !layout.cell_focus {
                        return AttrValue::Bool(false);
                    }
                    let rows = grid.order.with(|order| order.0.rows.len());
                    AttrValue::shared((rows + 1, layout.columns.len()))
                })),
            );
        }

        let has_rows = computed({
            let grid = grid.clone();
            move || grid.order.with(|order| !order.0.rows.is_empty())
        });
        // The header and the rows: built again only as the columns change how they are built.
        let mode = grid.follow(|layout| Mode { featured: layout.featured(), wide: layout.wide, cell_focus: layout.cell_focus });
        let content = {
            let grid = grid.clone();
            move |mode: Mode| {
                let content = if mode.featured { featured(&grid, mode, has_rows) } else { simple(&grid, has_rows) };
                // An open edit's field, built again, takes the focus back.
                if untrack(|| grid.edit.with(Option::is_some)) {
                    focus(grid.editor_id());
                }
                content
            }
        };
        let content = built_as(mode, content);
        let empty_view = {
            let id = grid.ids.own_part(|id| format!("{id}-empty"));
            let body_height = grid.body_height_prop();
            let child = match empty.unwrap_or_else(|| Empty::Text(Prop::Static(NO_RESULTS.to_string()))) {
                Empty::Text(Prop::Static(text)) => create(Text, move |p| p.size(13).color("var(--muted-foreground)").children(move || text)),
                Empty::Text(text) => {
                    let text = text.with_default(NO_RESULTS.to_string());
                    create(Text, move |p| p.size(13).color("var(--muted-foreground)").children(move || move || text.get()))
                }
                Empty::Node(node) => node,
                Empty::Build(build) => crate::view::dynamic(move || build()),
            };
            let look = |height: f64| Style::new().with(StyleKey::Height, height).with(StyleKey::Align, "center").with(StyleKey::Justify, "center");
            create(View, move |p| {
                let p = match id {
                    Some(id) => p.id(id),
                    None => p,
                };
                p.style(style_prop(body_height.map(look))).children(move || child)
            })
        };
        let empty = create(Show, move |p| p.when(move || has_rows.get()).fallback(empty_view).children(|| ()));
        edit_watch(&grid);
        follow_shown(&grid);
        root.children((content, empty));
        root.into_node()
    })
}

/// A style prop of a fixed or followed style.
fn style_prop(style: Prop<Style>) -> StyleProp {
    match style {
        Prop::Static(style) => style.into_prop(),
        Prop::Dynamic(read) => StyleProp::Dynamic(read),
    }
}

/// What `make` builds of `kind`: once for a fixed one; else built again as it changes (`rebuilt`).
fn built_as<T: Clone + 'static>(kind: Prop<T>, make: impl Fn(T) -> Node + 'static) -> Node {
    match kind {
        Prop::Static(kind) => make(kind),
        Prop::Dynamic(read) => rebuilt(move || read(), make),
    }
}

/// A region of what `make` builds of `read`'s value, built again as that changes. The first build
/// is at once; a later one comes after the flush that removes the last one's nodes, in the same
/// commit: native refuses a node created while a node of its id is still there, and a closure
/// child builds the new run first (an element's id stays its own while it lives, so the new
/// nodes' would go to arena ids).
fn rebuilt<T: 'static>(read: impl Fn() -> T + 'static, make: impl Fn(T) -> Node + 'static) -> Node {
    let anchor = dom::Element::fragment(None);
    let key = anchor.key();
    let make = Rc::new(make);
    let current: Rc<RefCell<Option<Node>>> = Rc::default();
    let generation = Rc::new(Cell::new(0u64));
    let region = effect(move || {
        let value = read();
        let place = {
            let (current, make) = (current.clone(), make.clone());
            move |value: T| {
                let node = untrack(|| crate::keyed::masked(|| make(value)));
                let removed = dom::with(|dom| dom.replace_children(key, node.keys().to_vec()));
                dom::dispose(&removed);
                *current.borrow_mut() = Some(node);
            }
        };
        let run = generation.get() + 1;
        generation.set(run);
        if run == 1 {
            place(value);
            return;
        }
        drop(current.borrow_mut().take());
        let removed = dom::with(|dom| dom.replace_children(key, Vec::new()));
        dom::dispose(&removed);
        let generation = generation.clone();
        enter_component();
        on_mount(move || {
            // A later run since owns the region, or the region went with what held it.
            if generation.get() == run && dom::with(|dom| dom.alive(key)) {
                place(value);
            }
        });
        exit_component();
    });
    dom::with(|dom| {
        if let Some(el) = dom.get_mut(key) {
            el.set_owner(Some(region.id()));
        }
    });
    anchor.into_node()
}

/// What `build` makes of each column shown, by its key: built once for a fixed layout; else kept by
/// key as the columns change (TSX's `key: column.key`), and moved as they move.
fn per_column<R: Record>(grid: &Grid<R>, build: impl Fn(String) -> Node + 'static) -> Node {
    match &grid.keys {
        Prop::Static(keys) => keys.iter().map(|key| build(key.clone())).collect::<Vec<Node>>().into_node(),
        Prop::Dynamic(keys) => {
            let keys = keys.clone();
            create(For, move |p| p.each(move || keys()).key(|key: &String| key.clone()).kept_children(build))
        }
    }
}

/// Element `key`'s handler `on` while `when` holds (TSX's `...(when ? { onX } : {})`): native sends
/// some events only to a node with their handler.
fn handler_while<P: 'static>(key: dom::Key, when: Prop<bool>, on: On<P>, f: impl FnMut(P) + 'static) {
    match when {
        Prop::Static(false) => {}
        Prop::Static(true) => {
            let handler = on.handler(f);
            drop(dom::with(|dom| dom.set_handler(key, on.name, handler)));
        }
        Prop::Dynamic(read) => {
            let handler = on.handler(f);
            effect(move || {
                let wanted = read();
                let gone = dom::with(|dom| {
                    let el = dom.get_mut(key)?;
                    if el.has_handler(on.name) == wanted {
                        return None;
                    }
                    let gone = if wanted {
                        el.push_handler((on.name, handler.clone()));
                        None
                    } else {
                        el.remove_handler(on.name)
                    };
                    dom.mark(key, dom::D_PROPS);
                    Some(gone)
                });
                drop(gone);
            });
        }
    }
}

/// An edit whose row or column the grid no longer shows ends as Escape ends it, the focus its field
/// had going to the same column's cell in the nearest row left (the column's header without
/// rows); an edit whose row or column moved is kept where it shows now.
fn edit_watch<R: Record>(grid: &Rc<Grid<R>>) {
    let grid = grid.clone();
    effect(move || {
        let order = grid.order.get();
        let index = grid.index.get();
        let layout = grid.layout();
        let Some(open) = grid.edit.get() else {
            return;
        };
        untrack(|| {
            let at = layout.at(&open.column);
            let row = RowAt { key: open.key.clone(), hash: open.hash };
            let place = at.and(grid.place(&row));
            if let (Some(at), Some(place)) = (at, place) {
                if place != open.row || at != open.at || open.order != order {
                    grid.edit.update(|edit| {
                        if let Some(edit) = edit {
                            edit.row = place;
                            edit.at = at;
                            edit.order = order.clone();
                            edit.index = index.clone();
                        }
                    });
                }
                return;
            }
            grid.edit.set(None);
            say("Edit cancelled".to_string(), false);
            let column = at.unwrap_or_else(|| open.at.min(layout.columns.len() - 1));
            // Nearest among the rows shown with it, the one after it first.
            let old = open.order.0.as_ref();
            let kept = (0..old.rows.len()).find_map(|distance| {
                [open.row + distance, open.row.wrapping_sub(distance)].into_iter().find_map(|from| {
                    let source = *old.rows.get(from)? as usize;
                    let hash = *open.index.0.hashes.get(source)?;
                    let now = *index.0.source.get(&hash)? as usize;
                    order.0.place_of(now)
                })
            });
            match kept {
                Some(place) => {
                    focus_cell(&grid, &layout, place, column);
                }
                None => focus(grid.head_id(&layout.columns[column].key)),
            }
        });
    });
}

/// Focuses column `at`'s cell in row `index` (the nearest row there is), scrolling it into view.
fn focus_cell<R: Record>(grid: &Grid<R>, layout: &Layout<R>, index: usize, at: usize) {
    let count = grid.count();
    let Some(column) = layout.columns.get(at) else {
        return;
    };
    if count == 0 {
        return;
    }
    let place = index.min(count - 1);
    grid.reveal(layout, place);
    if let Some(row) = grid.row_at(place) {
        focus(grid.cell_id(&row.key, &column.key));
    }
}

fn focus_row<R: Record>(grid: &Grid<R>, layout: &Layout<R>, index: usize) {
    grid.reveal(layout, index);
    if let Some(row) = grid.row_at(index) {
        focus(grid.row_id(&row.key));
    }
}

/// The text a cell shows of its row now (TSX `gridCell`'s text).
fn cell_text<R: Record>(grid: &Grid<R>, row: &RowAt, key: &str) -> String {
    let Some(source) = grid.source(row) else {
        return String::new();
    };
    let layout = grid.layout();
    let Some(column) = layout.column(key) else {
        return String::new();
    };
    grid.rows.with(|rows| rows.get(source).map(|data| column.value_of(data, source).text().into_owned()).unwrap_or_default())
}

/// A cell's content: what its column's `render` builds of its row, else its value's text, kept up
/// to date as the row changes; built again only as the column's `render` changes.
fn cell_content<R: Record>(grid: &Rc<Grid<R>>, row: &RowAt, key: String) -> Node {
    let render = grid.follow({
        let key = key.clone();
        move |layout| Render(layout.column(&key).and_then(|column| column.render.clone()))
    });
    let (grid, row) = (grid.clone(), row.clone());
    crate::view::follow(render, move |Render(render)| match render {
        Some(render) => {
            let (grid, row) = (grid.clone(), row.clone());
            crate::view::dynamic(move || {
                let source = grid.source(&row)?;
                let data = grid.rows.with(|rows| rows.get(source).cloned())?;
                Some(untrack(|| render(&data, source)))
            })
        }
        None => {
            // Its text, rewritten as it changes by the grid's one effect over the texts in view.
            let text = crate::dom::text_node(untrack(|| cell_text(&grid, &row, &key)).into());
            let at = text.keys()[0];
            grid.shown_texts.borrow_mut().insert(at, (row.clone(), key.clone()));
            let grid = grid.clone();
            on_cleanup(move || {
                grid.shown_texts.borrow_mut().remove(&at);
            });
            untrack(|| create(Text, move |p| p.size(13).children(move || text)))
        }
    })
}

/// One effect over the rows and texts in view: as the rows, their order, the selection, the
/// layout or the row height change, it rewrites what changed of each.
fn follow_shown<R: Record>(grid: &Rc<Grid<R>>) {
    let grid = grid.clone();
    effect(move || {
        grid.index.with(|_| ());
        grid.rows.with(|_| ());
        grid.chosen.with(|_| ());
        grid.selecting();
        grid.row_height();
        let layout = grid.layout();
        untrack(|| {
            let rows: Vec<(dom::Key, RowLook)> = grid
                .shown_rows
                .borrow_mut()
                .iter_mut()
                .filter_map(|(&key, (row, look))| {
                    let now = row_look(&grid, row);
                    (now != *look).then(|| {
                        *look = now;
                        (key, now)
                    })
                })
                .collect();
            for (key, look) in rows {
                write_row(key, look);
            }
            let texts: Vec<(dom::Key, String)> = grid
                .shown_texts
                .borrow()
                .iter()
                .filter_map(|(&at, (row, key))| {
                    let source = grid.source(row);
                    grid.rows.with(|rows| {
                        let value = source.zip(layout.column(key)).and_then(|(source, column)| rows.get(source).map(|data| column.value_of(data, source))).unwrap_or(CellValue::None);
                        let now = value.text();
                        let same = dom::with(|dom| dom.get(at).is_none_or(|el| el.text == now));
                        (!same).then(|| (at, now.into_owned()))
                    })
                })
                .collect();
            for (at, text) in texts {
                dom::with(|dom| dom.set_text(at, text.into()));
            }
        });
    });
}

/// The selected state of a row in view, as the selection changes.
fn row_selected<R: Record>(grid: &Rc<Grid<R>>, hash: u64) -> Computed<bool> {
    let grid = grid.clone();
    computed(move || grid.is_selected(hash))
}

fn row_style(row_height: f64, selected: bool) -> Style {
    Style::new()
        .with(StyleKey::Width, "100%")
        .with(StyleKey::Height, row_height)
        .with(StyleKey::Shrink, 0)
        .with(StyleKey::Direction, "row")
        .with(StyleKey::Radius, 0)
        .with(StyleKey::Background, if selected { StyleValue::from(ThemeColor::Muted) } else { StyleValue::from(TRANSPARENT) })
        .with(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::Muted))
        .with(StyleKey::BorderWidth, sides(None, None, None, Some(1.0)))
        .with(StyleKey::BorderColor, ThemeColor::Border)
}

/// The control of a row that takes focus itself (no cell focus).
fn row_control(label: String, selectable: bool, selected: bool) -> ControlProps {
    if selectable { ControlProps::new("option").label(label).selected(selected) } else { ControlProps::new("row").label(label) }
}

/// What a row's control and look are made of now (tracked by the running computation).
fn row_look<R: Record>(grid: &Grid<R>, row: &RowAt) -> RowLook {
    RowLook { source: grid.source(row), selected: grid.is_selected(row.hash), selectable: grid.selecting() != Selecting::None, height: grid.row_height() }
}

/// Writes row element `key`'s control and look made of `look`.
fn write_row(key: dom::Key, look: RowLook) {
    let label = format!("Row {}", look.source.map_or(0, |source| source + 1));
    let (control, style) = (row_control(label, look.selectable, look.selected), row_style(look.height, look.selected));
    dom::wrote(key, |dom| {
        dom.set_attr(key, &CONTROL, AttrValue::shared(control), D_PROPS);
        dom.replace_style(key, style);
    });
}

/// A row that takes focus and presses itself (TSX's row `Pressable`).
fn pressable_row<R: Record>(grid: &Rc<Grid<R>>, row: RowAt, children: impl FnOnce() -> Node + 'static) -> Node {
    let selectable = grid.selecting.clone().map(|selecting| selecting != Selecting::None);
    let multiple = grid.selecting.clone().map(|selecting| selecting == Selecting::Multiple);
    let on_click = {
        let (grid, row) = (grid.clone(), row.clone());
        move |event: PointerDetails| grid.press(&row, &event)
    };
    let on_key = {
        let (grid, row) = (grid.clone(), row.clone());
        move |key: String| {
            if let Some(gesture) = key_gesture(&key) {
                grid.select(&row, gesture);
            }
        }
    };
    let id = grid.part(format!("-row-{}", key_text(&row.key)));
    let grid = grid.clone();
    create(Pressable, move |p| {
        let p = p.id(id);
        let key = p.element().key();
        handler_while(key, multiple, ON_KEY_DOWN, on_key);
        let p = match selectable {
            Prop::Static(false) => p,
            selectable => p.rovingGroup(selectable),
        };
        // Its control and its look follow its place, the selection and the row height: written
        // now, then as they change by the grid's one effect over the rows in view.
        let look = untrack(|| row_look(&grid, &row));
        write_row(key, look);
        grid.shown_rows.borrow_mut().insert(key, (row, look));
        on_cleanup(move || {
            grid.shown_rows.borrow_mut().remove(&key);
        });
        p.onClick(on_click).children(children)
    })
}

/// The type-ahead name of a row: its first column's text.
fn row_name<R: Record>(grid: &Grid<R>, layout: &Layout<R>, source: usize) -> Option<String> {
    let column = layout.columns.first()?;
    grid.rows.with(|rows| rows.get(source).map(|row| column.value_of(row, source).text().into_owned()))
}

/// The list of rows (`VirtualList` of row indices); in a grid that scrolls sideways, with the
/// header in it.
fn rows_list<R: Record>(grid: &Rc<Grid<R>>, mode: Mode, header: Option<Node>, has_rows: Computed<bool>, render: impl Fn(&Rc<Grid<R>>, RowAt) -> Node + 'static) -> Node {
    let grid_items = grid.clone();
    let items = move || grid_items.order.with(|order| order.0.rows.clone());
    let key_of = {
        let grid = grid.clone();
        move |&source: &u32, _: usize| grid.rows.with(|rows| (grid.row_key)(&rows[source as usize], source as usize))
    };
    let build = {
        let grid = grid.clone();
        move |source: u32, _: usize| {
            let key = untrack(|| grid.rows.with(|rows| (grid.row_key)(&rows[source as usize], source as usize)));
            let hash = key_hash(&key);
            // A row shows its key's data whatever index it is at: rendered again for another
            // `items`, it keeps what it built.
            crate::keyed::component(hash, || render(&grid, RowAt { key, hash }))
        }
    };
    let id = grid.ids.own_part(|id| format!("{id}-body"));
    let on_scroll = grid.on_scroll.clone();
    // Without rows, a grid that scrolls sideways keeps its header in a list of none, which clips it
    // and scrolls it as its rows would.
    let height: Prop<f64> = if mode.wide {
        let grid = grid.clone();
        Prop::Dynamic(Rc::new(move || if has_rows.get() { grid.body_height() + HEADER_HEIGHT } else { HEADER_HEIGHT }))
    } else {
        grid.body_height_prop()
    };
    let wide = mode.wide.then(|| (grid.follow(|layout| layout.content_width), header));
    let (grid_names, grid_ids) = (grid.clone(), grid.clone());
    let kept = {
        let grid = grid.clone();
        move || grid.edit.with(|edit| edit.as_ref().map_or(-1.0, |edit| edit.row as f64))
    };
    let type_ahead = {
        let grid = grid.clone();
        move |event: TypeAhead| cell_type_ahead(&grid, event)
    };
    let (row_height, overscan) = (grid.row_height.clone(), grid.overscan.clone());
    let offset = {
        let grid = grid.clone();
        move || (grid.offset)()
    };
    create(VirtualList::<u32>, move |p| {
        let p = match id {
            Some(id) => p.id(id),
            None => p,
        };
        let p = p.items(items).itemHeight(row_height).height(height).offset(offset).overscan(overscan).keyForItem(key_of);
        let p = match on_scroll {
            Some(on_scroll) => p.onScroll(move |offset, max, source| (on_scroll.borrow_mut())(offset, max, source)),
            None => p,
        };
        let p = match wide {
            Some((content_width, header)) => {
                let p = p.headerHeight(HEADER_HEIGHT).contentWidth(content_width);
                match header {
                    Some(header) => p.header(header),
                    None => p,
                }
            }
            None => p,
        };
        let p = if mode.cell_focus {
            p.keepMounted(kept).onTypeAhead(type_ahead)
        } else {
            p.typeAheadLabel(move |&source: &u32, _| row_name(&grid_names, &grid_names.layout(), source as usize)).itemFocusId(move |&source: &u32, _| {
                let key = grid_ids.rows.with(|rows| (grid_ids.row_key)(&rows[source as usize], source as usize));
                grid_ids.row_id(&key)
            })
        };
        p.renderItem(build)
    })
}

/// The header's row (`HEADER_HEIGHT` tall).
fn header_row(id: Option<Prop<String>>, mode: Mode, cells: Node) -> Node {
    create(Row, move |p| {
        let p = match id {
            Some(id) => p.id(id),
            None => p,
        };
        let style = Style::new()
            .with(StyleKey::Width, "100%")
            .with(StyleKey::Height, HEADER_HEIGHT)
            .with(StyleKey::Shrink, 0)
            .with(StyleKey::BorderWidth, sides(None, None, None, Some(1.0)))
            .with(StyleKey::BorderColor, ThemeColor::Border);
        if !mode.featured {
            return p.style(style.with(StyleKey::Background, TRANSPARENT)).children(move || cells);
        }
        // Raised over the rows scrolling under it, and what they raise.
        let p = p.control(ControlProps::new("row"));
        let p = if mode.cell_focus { p.aria(Prop::Static(Aria { row_index: Some(1.0), ..Aria::default() })) } else { p };
        let mut style = style.with(StyleKey::Background, if mode.wide { StyleValue::from(ThemeColor::Card) } else { StyleValue::from(TRANSPARENT) });
        if mode.wide {
            style.set(StyleKey::ZIndex, 3);
        }
        p.style(style).children(move || cells)
    })
}

/// The header, then the rows while there are rows (the grid shows `empty` without).
fn header_and_rows<R: Record>(grid: &Rc<Grid<R>>, mode: Mode, header: Node, has_rows: Computed<bool>, render: impl Fn(&Rc<Grid<R>>, RowAt) -> Node + Copy + 'static) -> Node {
    let grid = grid.clone();
    let body = move || rows_list(&grid, mode, None, has_rows, render);
    (header, create(Show, move |p| p.when(move || has_rows.get()).children(body))).into_node()
}

/// A grid without frozen, resizable, reorderable or editable columns.
fn simple<R: Record>(grid: &Rc<Grid<R>>, has_rows: Computed<bool>) -> Node {
    let cells = {
        let grid_cells = grid.clone();
        per_column(grid, move |key| simple_header_slot(&grid_cells, key))
    };
    let header = header_row(grid.ids.own_part(|id| format!("{id}-header")), Mode::default(), cells);
    header_and_rows(grid, Mode::default(), header, has_rows, |grid: &Rc<Grid<R>>, row: RowAt| simple_row(grid, row))
}

fn simple_row<R: Record>(grid: &Rc<Grid<R>>, row: RowAt) -> Node {
    let cells = {
        let (grid, row) = (grid.clone(), row.clone());
        move || {
            let grid_cells = grid.clone();
            per_column(&grid, move |key| simple_cell(&grid_cells, &row, key))
        }
    };
    pressable_row(grid, row, cells)
}

fn simple_cell<R: Record>(grid: &Rc<Grid<R>>, row: &RowAt, key: String) -> Node {
    let look = |grid: &Grid<R>, layout: &Rc<Layout<R>>, key: &str| {
        grid.cell_look(layout, key, CellKind::Simple, false, false, || {
            let Some(column) = layout.column(key) else {
                return Style::new();
            };
            layout
                .size_of(column, Style::new())
                .with(StyleKey::Height, "100%")
                .with(StyleKey::Padding, cell_padding())
                .with(StyleKey::Align, column.align.clone().unwrap_or_else(|| "start".into()))
                .with(StyleKey::Justify, "center")
        })
    };
    let style = match &grid.layout {
        Prop::Static(layout) => Prop::Static(look(grid, layout, &key)),
        Prop::Dynamic(_) => {
            let (grid, key) = (grid.clone(), key.clone());
            Prop::Dynamic(Rc::new(move || look(&grid, &grid.layout(), &key)))
        }
    };
    let content = cell_content(grid, row, key);
    create(View, move |p| p.style(style_prop(style)).children(move || content))
}

/// A header cell lays its label out in a row: the column's alignment is `justify` there.
fn justify_of<R>(column: &DataGridColumn<R>) -> String {
    match column.align.as_deref() {
        Some(align @ ("center" | "end")) => align.to_string(),
        _ => "start".to_string(),
    }
}

/// A column's header label, built again only as its `header` changes.
fn header_label<R: Record>(grid: &Grid<R>, key: &str) -> Node {
    let key = key.to_string();
    let header = grid.follow(move |layout| Label(layout.column(&key).map(|column| column.header.clone())));
    crate::view::follow(header, |Label(header)| header.map(|header| untrack(|| header_content(&header))))
}

/// A plain grid's header cell: a button while its column sorts (built again as that changes).
fn simple_header_slot<R: Record>(grid: &Rc<Grid<R>>, key: String) -> Node {
    let sortable = grid.follow({
        let key = key.clone();
        move |layout| layout.column(&key).is_some_and(|column| column.sortable)
    });
    let grid = grid.clone();
    built_as(sortable, move |sortable| simple_header(&grid, key.clone(), sortable))
}

fn simple_header<R: Record>(grid: &Rc<Grid<R>>, key: String, sortable: bool) -> Node {
    let style = grid.follow({
        let key = key.clone();
        move |layout| {
            let Some(column) = layout.column(&key) else {
                return Style::new();
            };
            let style = layout
                .size_of(column, Style::new())
                .with(StyleKey::Height, "100%")
                .with(StyleKey::Padding, cell_padding())
                .with(StyleKey::Direction, "row")
                .with(StyleKey::Align, "center")
                .with(StyleKey::Justify, justify_of(column))
                .with(StyleKey::Gap, 5);
            if !sortable {
                return style;
            }
            style
                .with(StyleKey::Radius, 0)
                .with(StyleKey::Background, TRANSPARENT)
                .with(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::Muted))
                .with(StyleKey::Focus, Style::new().with(StyleKey::OutlineWidth, 0).with(StyleKey::OutlineStyle, "none"))
        }
    });
    let label = header_label(grid, &key);
    let arrow = sort_arrow(key.clone(), grid.sort.clone());
    if !sortable {
        return create(Row, move |p| p.style(style_prop(style)).children(move || (label, arrow)));
    }
    let name = grid.follow({
        let key = key.clone();
        move |layout| {
            layout.column(&key).map_or_else(
                || key.clone(),
                |column| match &column.header {
                    ColumnHeader::Text(text) => text.clone(),
                    ColumnHeader::View(_) => column.key.clone(),
                },
            )
        }
    });
    let sort = grid.sort.clone();
    let on_click = {
        let (grid, key) = (grid.clone(), key.clone());
        move |_| grid.sort_by(&key)
    };
    let id = {
        let key = key.clone();
        grid.ids.own_part(move |id| format!("{id}-sort-{key}"))
    };
    create(Pressable, move |p| {
        let p = match id {
            Some(id) => p.id(id),
            None => p,
        };
        p.control(move || ControlProps::new("button").label(format!("Sort by {}", name.get())).sortDirection(sort_direction(sort(), &key)))
            .onClick(on_click)
            .style(style_prop(style))
            .children(move || (label, arrow))
    })
}

/// A grid with frozen, resizable, reorderable or editable columns (TSX `gridWithColumnFeatures`):
/// frozen or resizable ones make it scroll sideways, its header sticking to the top inside the
/// scroll and its frozen columns to its sides; editable ones give each cell keyboard focus.
fn featured<R: Record>(grid: &Rc<Grid<R>>, mode: Mode, has_rows: Computed<bool>) -> Node {
    let cells = {
        let grid_cells = grid.clone();
        per_column(grid, move |key| header_slot(&grid_cells, mode, key))
    };
    let header = header_row(grid.ids.own_part(|id| format!("{id}-header")), mode, cells);
    let render = move |grid: &Rc<Grid<R>>, row: RowAt| featured_row(grid, mode, row);
    if mode.wide {
        return rows_list(grid, mode, Some(header), has_rows, render);
    }
    header_and_rows(grid, mode, header, has_rows, render)
}

/// The width a resize asks for, rounded within the column's bounds; told when it changes.
fn resize_to<R: Record>(grid: &Grid<R>, key: &str, width: f64) -> f64 {
    // The bounds and width the app gives it now.
    let (min, max, now) = grid.columns.with_untracked(|columns| {
        let column = columns.0.iter().find(|column| column.key == key);
        (
            column.and_then(|column| column.min_width).unwrap_or(DEFAULT_MIN_WIDTH),
            column.and_then(|column| column.max_width).unwrap_or(f64::INFINITY),
            column.and_then(DataGridColumn::numeric_width),
        )
    });
    let next = width.max(min).min(max).round();
    if Some(next) != now
        && let Some(on_column_resize) = &grid.on_column_resize
    {
        on_column_resize(key.to_string(), next);
    }
    next
}

fn say_width<R: Record>(grid: &Grid<R>, key: &str, width: f64) {
    let name = grid.layout().column(key).map_or_else(|| key.to_string(), |column| column.name().to_string());
    say(format!("{name} column, {} pixels wide", number_text(width)), false);
}

/// The text's width as a cell lays it out (TSX `textAdvance`).
fn text_advance(text: &str, size: f64, weight: f64) -> f64 {
    let family = tokens::FONT_FAMILY.as_bytes();
    let padded = (family.len() + 3) & !3;
    let mut input = Vec::with_capacity(32 + padded + text.len());
    input.extend_from_slice(&(size as f32).to_le_bytes());
    input.extend_from_slice(&(weight as f32).to_le_bytes());
    input.extend_from_slice(&0u32.to_le_bytes());
    // Plain text: no letter or word spacing, a line height of 1.
    input.extend_from_slice(&0u32.to_le_bytes());
    input.extend_from_slice(&0f32.to_le_bytes());
    input.extend_from_slice(&0f32.to_le_bytes());
    input.extend_from_slice(&1f32.to_le_bytes());
    input.extend_from_slice(&(family.len() as u32).to_le_bytes());
    input.extend_from_slice(family);
    input.resize(32 + padded, 0);
    input.extend_from_slice(text.as_bytes());
    tarve_native::host::canvas_measure_text(&input).map_or(0.0, |metrics| f64::from(metrics.width))
}

/// The width that shows the column's widest text whole: its header's, or a value of the rows in
/// view (TSX `fit`).
fn fit<R: Record>(grid: &Grid<R>, key: &str) -> f64 {
    let layout = grid.layout();
    let Some(column) = layout.column(key) else {
        return 0.0;
    };
    let scale = crate::api::viewport().font_scale;
    let mut widest = match &column.header {
        ColumnHeader::Text(text) => text_advance(text, 12.0 * scale, 600.0),
        ColumnHeader::View(_) => 0.0,
    };
    if column.sortable {
        widest += 5.0 + text_advance("↓", 11.0 * scale, 400.0);
    }
    let scrolled = grid.scrolled(&layout);
    let count = grid.count();
    let row_height = grid.row_height();
    let first = (scrolled / row_height).floor() as usize;
    let last = count.min(((scrolled + grid.list_height(&layout) - layout.header_height()) / row_height).ceil().max(0.0) as usize);
    let mut seen: FxHashSet<String> = FxHashSet::default();
    untrack(|| {
        grid.order.with(|order| {
            grid.rows.with(|rows| {
                for &source in order.0.rows.iter().take(last).skip(first) {
                    let source = source as usize;
                    let value = column.value_of(&rows[source], source);
                    if value.is_none() {
                        continue;
                    }
                    let text = value.text().into_owned();
                    if seen.contains(&text) {
                        continue;
                    }
                    widest = widest.max(text_advance(&text, 13.0 * scale, 400.0));
                    seen.insert(text);
                }
            })
        })
    });
    widest.ceil() + 20.0
}

fn move_column<R: Record>(grid: &Grid<R>, layout: &Layout<R>, from: usize, to: usize) {
    let (Some(column), Some(target)) = (layout.columns.get(from), layout.columns.get(to)) else {
        return;
    };
    if to == from || target.frozen != column.frozen {
        return;
    }
    let mut order: Vec<String> = layout.columns.iter().map(|other| other.key.clone()).collect();
    let key = order.remove(from);
    order.insert(to, key);
    let count = order.len();
    if let Some(on_column_reorder) = &grid.on_column_reorder {
        on_column_reorder.call(order);
    }
    say(format!("{} column moved to position {} of {count}", column.name(), to + 1), false);
}

/// Focuses the first header from `index` on, `step` by `step`, that takes focus.
fn focus_header<R: Record>(grid: &Grid<R>, layout: &Layout<R>, index: isize, step: isize) {
    let mut at = index;
    while at >= 0 && (at as usize) < layout.columns.len() {
        let column = &layout.columns[at as usize];
        if layout.header_focus(column) {
            focus(grid.head_id(&column.key));
            return;
        }
        at += step;
    }
}

fn header_key<R: Record>(grid: &Grid<R>, column_key: &str, pressed: &str) {
    let layout = grid.layout();
    let Some(at) = layout.at(column_key) else {
        return;
    };
    let column = &layout.columns[at];
    let at_signed = at as isize;
    match mirrored_key(pressed, grid.rtl()).as_ref() {
        "ArrowLeft" => focus_header(grid, &layout, at_signed - 1, -1),
        "ArrowRight" => focus_header(grid, &layout, at_signed + 1, 1),
        "Home" => focus_header(grid, &layout, 0, 1),
        "End" => focus_header(grid, &layout, layout.columns.len() as isize - 1, -1),
        "ArrowDown" => {
            if grid.count() == 0 {
                return;
            }
            if layout.cell_focus { focus_cell(grid, &layout, 0, at) } else { focus_row(grid, &layout, 0) }
        }
        key @ ("ShiftArrowLeft" | "ShiftArrowRight") if column.reorderable => {
            let to = if key == "ShiftArrowRight" { at + 1 } else { at.wrapping_sub(1) };
            move_column(grid, &layout, at, to);
        }
        key @ ("WordLeft" | "WordRight") if column.resizable => {
            let step = if key == "WordRight" { RESIZE_STEP } else { -RESIZE_STEP };
            let width = resize_to(grid, column_key, column.numeric_width().unwrap_or_default() + step);
            say_width(grid, column_key, width);
        }
        _ => {}
    }
}

fn resize_handle<R: Record>(grid: &Rc<Grid<R>>, key: String) -> Node {
    let on_start = {
        let (grid, key) = (grid.clone(), key.clone());
        move |point: Point| {
            let width = grid.layout().column(&key).and_then(DataGridColumn::numeric_width).unwrap_or_default();
            *grid.resize.borrow_mut() = Some(Resize { column: key.clone(), width, x: point.x, last: width });
        }
    };
    let on_move = {
        let (grid, key) = (grid.clone(), key.clone());
        move |moved: DragMove| {
            let held = grid.resize.borrow().as_ref().filter(|held| held.column == key).map(|held| (held.width, held.x));
            if let Some((width, x)) = held {
                let delta = if grid.rtl() { x - moved.x } else { moved.x - x };
                let last = resize_to(&grid, &key, width + delta);
                if let Some(held) = grid.resize.borrow_mut().as_mut() {
                    held.last = last;
                }
            }
        }
    };
    let on_end = {
        let (grid, key) = (grid.clone(), key.clone());
        move |end: DragEnd| {
            let held = grid.resize.borrow_mut().take_if(|held| held.column == key);
            let Some(held) = held else {
                return;
            };
            // Escape puts it back as it was.
            let width = if end.cancelled { resize_to(&grid, &key, held.width) } else { held.last };
            say_width(&grid, &key, width);
        }
    };
    let on_double = {
        let (grid, key) = (grid.clone(), key.clone());
        move |_| {
            let width = fit(&grid, &key);
            let width = resize_to(&grid, &key, width);
            say_width(&grid, &key, width);
        }
    };
    let id = grid.part(format!("-resize-{key}"));
    // Centred on the column's end edge, over the next column's header too (raised over it), so a
    // press either side of the edge resizes rather than takes the header.
    let style = grid.rtl.clone().map(|rtl| {
        let mut style = Style::new().with(StyleKey::Position, "absolute").with(StyleKey::Top, 0);
        style.set(if rtl { StyleKey::Left } else { StyleKey::Right }, -RESIZE_HIT / 2.0);
        style
            .with(StyleKey::Width, RESIZE_HIT)
            .with(StyleKey::Height, "100%")
            .with(StyleKey::ZIndex, 1)
            .with(StyleKey::Radius, 0)
            .with(StyleKey::Cursor, "col-resize")
            .with(StyleKey::Background, TRANSPARENT)
            .with(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::Border))
    });
    create(Pressable, move |p| {
        p.id(id)
            .focusable(false)
            .draggable(true)
            .aria_hidden(true)
            .onDragStart(on_start)
            .onDragMove(on_move)
            .onDragEnd(on_end)
            .onDoubleClick(on_double)
            .style(style_prop(style))
    })
}

/// A header cell of a grid with column features: one that takes focus (cell focus, or a column
/// that sorts, moves or resizes) presses (built again as that changes).
fn header_slot<R: Record>(grid: &Rc<Grid<R>>, mode: Mode, key: String) -> Node {
    let focusable = grid.follow({
        let key = key.clone();
        move |layout| layout.column(&key).is_some_and(|column| layout.header_focus(column))
    });
    let grid = grid.clone();
    built_as(focusable, move |focusable| header_cell(&grid, mode, key.clone(), focusable))
}

fn header_cell<R: Record>(grid: &Rc<Grid<R>>, mode: Mode, key: String, focusable: bool) -> Node {
    let head_id = grid.part(format!("-head-{key}"));
    // A header dragged over this one goes to its place: a bar on the side it lands.
    let style = {
        let (grid, key) = (grid.clone(), key.clone());
        move || {
            let head_id = grid.head_id(&key);
            let layout = grid.layout();
            let Some(at) = layout.at(&key) else {
                return Style::new();
            };
            let column = &layout.columns[at];
            let style = layout
                .size_of(column, Style::new())
                .with(StyleKey::Height, "100%")
                .with(StyleKey::Padding, cell_padding())
                .with(StyleKey::Direction, "row")
                .with(StyleKey::Align, "center")
                .with(StyleKey::Justify, justify_of(column));
            let mut style = layout.pinned(column, StyleValue::from(ThemeColor::Card), Some(2.0), style.with(StyleKey::Gap, 5));
            let over = grid.drag.with(|drag| {
                let (dragged, over) = drag.as_ref()?;
                let from = layout.at(dragged)?;
                (from != at && over.as_deref() == Some(head_id.as_str()) && layout.columns[from].frozen == column.frozen).then_some(from)
            });
            if let Some(from) = over {
                let left = (at > from) == grid.rtl();
                style.set(StyleKey::BorderWidth, if left { sides(Some(2.0), None, None, None) } else { sides(None, Some(2.0), None, None) });
                style.set(StyleKey::BorderColor, ThemeColor::Primary);
            }
            if focusable {
                style.set(StyleKey::Radius, 0);
                style.set(StyleKey::Background, if layout.stuck.contains_key(&key) { StyleValue::from(ThemeColor::Card) } else { StyleValue::from(TRANSPARENT) });
                style.set(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::Muted));
            }
            style
        }
    };
    let name = grid.follow({
        let key = key.clone();
        move |layout| layout.column(&key).map_or_else(|| key.clone(), |column| column.name().to_string())
    });
    let control = {
        let (sort, key) = (grid.sort.clone(), key.clone());
        move || ControlProps::new("columnheader").label(name.get()).sortDirection(sort_direction(sort(), &key))
    };
    let aria = mode.cell_focus.then(|| {
        let key = key.clone();
        grid.follow(move |layout| layout.at(&key).map_or(0.0, |at| at as f64 + 1.0)).map(|index| Aria { col_index: Some(index), ..Aria::default() })
    });
    let reordering = grid.follow(|layout| layout.reordering);
    let label = header_label(grid, &key);
    let arrow = sort_arrow(key.clone(), grid.sort.clone());
    let handle = {
        let resizable = grid.follow({
            let key = key.clone();
            move |layout| layout.column(&key).is_some_and(|column| column.resizable)
        });
        let (grid, key) = (grid.clone(), key.clone());
        crate::view::follow(resizable, move |resizable| resizable.then(|| untrack(|| resize_handle(&grid, key.clone()))))
    };
    if !focusable {
        return create(View, move |p| {
            let p = p.id(head_id).control(control);
            let p = match aria {
                Some(aria) => p.aria(aria),
                None => p,
            };
            let p = match reordering {
                Prop::Static(false) => p,
                reordering => p.dropTarget(reordering),
            };
            p.style(style).children(move || (label, arrow, handle))
        });
    }
    let on_key = {
        let (grid, key) = (grid.clone(), key.clone());
        move |pressed: String| header_key(&grid, &key, &pressed)
    };
    let on_click = {
        let (grid, key) = (grid.clone(), key.clone());
        move |_| {
            if grid.layout().column(&key).is_some_and(|column| column.sortable) {
                grid.sort_by(&key);
            }
        }
    };
    let on_drag_move = {
        let (grid, key) = (grid.clone(), key.clone());
        move |moved: DragMove| {
            let next = Some((key.clone(), moved.over));
            if untrack(|| grid.drag.get()) != next {
                grid.drag.set(next);
            }
        }
    };
    let on_drag_end = {
        let (grid, key) = (grid.clone(), key.clone());
        move |end: DragEnd| {
            grid.drag.set(None);
            if end.cancelled {
                return;
            }
            let Some(target) = end.target else {
                return;
            };
            let layout = grid.layout();
            if let (Some(from), Some(to)) = (layout.at(&key), layout.columns.iter().position(|other| grid.head_id(&other.key) == target)) {
                move_column(&grid, &layout, from, to);
            }
        }
    };
    let draggable = grid.follow(move |layout| layout.column(&key).is_some_and(|column| column.reorderable));
    create(Pressable, move |p| {
        let p = p.id(head_id).control(control);
        let p = match aria {
            Some(aria) => p.aria(aria),
            None => p,
        };
        let p = match reordering {
            Prop::Static(false) => p,
            reordering => p.dropTarget(reordering),
        };
        // The headers that take focus are one Tab stop, the arrows moving between them.
        let p = p.rovingGroup(true).onClick(on_click);
        let p = match draggable {
            Prop::Static(false) => p,
            draggable => p.draggable(draggable),
        };
        p.onDragMove(on_drag_move).onDragEnd(on_drag_end).onKeyDown(on_key).style(style).children(move || (label, arrow, handle))
    })
}

/// A row of a grid with column features: cells that take focus themselves (cell focus), or a row
/// that does.
fn featured_row<R: Record>(grid: &Rc<Grid<R>>, mode: Mode, row: RowAt) -> Node {
    let selected = row_selected(grid, row.hash);
    let raised = mode.cell_focus.then(|| {
        let (grid, hash) = (grid.clone(), row.hash);
        computed(move || grid.edit.with(|edit| edit.as_ref().is_some_and(|edit| edit.hash == hash && edit.error.is_some())))
    });
    let cells = {
        let (grid, row) = (grid.clone(), row.clone());
        move || {
            let grid_cells = grid.clone();
            per_column(&grid, move |key| body_cell(&grid_cells, mode, &row, key, selected, raised))
        }
    };
    if !mode.cell_focus {
        return pressable_row(grid, row, cells);
    }
    let id = grid.part(format!("-row-{}", key_text(&row.key)));
    let label = {
        let (grid, row) = (grid.clone(), row.clone());
        move || format!("Row {}", grid.source(&row).map_or(0, |source| source + 1))
    };
    let place = {
        let (grid, row) = (grid.clone(), row.clone());
        move || grid.place(&row).map_or(0.0, |place| place as f64 + 2.0)
    };
    let (control_grid, style_grid) = (grid.clone(), grid.clone());
    create(View, move |p| {
        p.id(id)
            .control(move || {
                let control = ControlProps::new("row").label(label());
                if control_grid.selecting() != Selecting::None { control.selected(selected.get()) } else { control }
            })
            .aria(move || Aria { row_index: Some(place()), ..Aria::default() })
            .style(move || row_style(style_grid.row_height(), selected.get()))
            .children(cells)
    })
}

fn body_cell<R: Record>(grid: &Rc<Grid<R>>, mode: Mode, row: &RowAt, key: String, selected: Computed<bool>, raised: Option<Computed<bool>>) -> Node {
    // An edit's error, shown over the rows around it, stays under the frozen cells beside it.
    let style = {
        let (grid, key) = (grid.clone(), key.clone());
        move || {
            let layout = grid.layout();
            let (selected, raised) = (selected.get(), raised.is_some_and(|raised| raised.get()));
            let kind = if mode.cell_focus { CellKind::Focusable } else { CellKind::Body };
            grid.cell_look(&layout, &key, kind, selected, raised, || {
                let Some(column) = layout.column(&key) else {
                    return Style::new();
                };
                let base = layout
                    .size_of(column, Style::new())
                    .with(StyleKey::Height, "100%")
                    .with(StyleKey::Padding, cell_padding())
                    .with(StyleKey::Align, column.align.clone().unwrap_or_else(|| "start".into()))
                    .with(StyleKey::Justify, "center");
                let background = if selected { StyleValue::from(ThemeColor::Muted) } else { StyleValue::from(ThemeColor::Card) };
                let mut style = layout.pinned(column, background.clone(), raised.then_some(2.0), base);
                if mode.cell_focus {
                    style.set(StyleKey::Radius, 0);
                    style.set(StyleKey::Background, if layout.stuck.contains_key(&key) { background } else { StyleValue::from(TRANSPARENT) });
                }
                style
            })
        }
    };
    if !mode.cell_focus {
        let content = cell_content(grid, row, key);
        return create(View, move |p| p.style(style).children(move || content));
    }
    let name = cell_name(&row.key, &key);
    let id = grid.part(format!("-cell-{name}"));
    grid.cells.borrow_mut().insert(name.clone(), (row.key.clone(), row.hash, key.clone()));
    {
        let grid = grid.clone();
        on_cleanup(move || {
            grid.cells.borrow_mut().remove(&name);
        });
    }
    let can_edit = {
        let (grid, row, key) = (grid.clone(), row.clone(), key.clone());
        move || {
            let layout = grid.layout();
            let Some(column) = layout.column(&key) else {
                return false;
            };
            grid.source(&row).is_some_and(|source| grid.rows.with(|rows| rows.get(source).is_some_and(|data| column.editable.of(data, source))))
        }
    };
    // Whether a double click edits it: fixed for a fixed column that edits always or never.
    let editable: Prop<bool> = match &grid.layout {
        Prop::Static(layout) => match layout.column(&key).map(|column| &column.editable) {
            Some(Editable::Yes) => Prop::Static(true),
            Some(Editable::If(_)) => Prop::Dynamic(Rc::new(can_edit.clone())),
            _ => Prop::Static(false),
        },
        Prop::Dynamic(_) => Prop::Dynamic(Rc::new(can_edit.clone())),
    };
    let editing = {
        let (grid, key, hash) = (grid.clone(), key.clone(), row.hash);
        computed(move || grid.edit.with(|edit| edit.as_ref().is_some_and(|edit| edit.hash == hash && edit.column == key)))
    };
    let on_click = {
        let (grid, row, key, can_edit) = (grid.clone(), row.clone(), key.clone(), can_edit.clone());
        move |event: PointerDetails| {
            // Enter or Space (a click from the keyboard) edits an editable cell; a press selects the row.
            if event.click_count == 0 && untrack(&can_edit) {
                start_edit(&grid, &row, &key, None);
                return;
            }
            grid.press(&row, &event);
        }
    };
    let on_double = {
        let (grid, row, key, can_edit) = (grid.clone(), row.clone(), key.clone(), can_edit.clone());
        move |_: PointerDetails| {
            if untrack(&can_edit) {
                start_edit(&grid, &row, &key, None);
            }
        }
    };
    let on_key = {
        let (grid, row, key) = (grid.clone(), row.clone(), key.clone());
        move |pressed: String| cell_key(&grid, &row, &key, &pressed)
    };
    let aria = {
        let (grid, key) = (grid.clone(), key.clone());
        move || Aria { col_index: Some(grid.layout().at(&key).map_or(0.0, |at| at as f64 + 1.0)), read_only: !can_edit(), ..Aria::default() }
    };
    let control = {
        let grid = grid.clone();
        move || {
            let control = ControlProps::new("gridcell");
            if grid.selecting() != Selecting::None { control.selected(selected.get()) } else { control }
        }
    };
    let content = {
        let (grid, row) = (grid.clone(), row.clone());
        move || if editing.get() { untrack(|| editor(&grid, &row, &key)) } else { untrack(|| cell_content(&grid, &row, key.clone())) }
    };
    create(Pressable, move |p| {
        let p = p.id(id).control(control).aria(aria).onClick(on_click);
        handler_while(p.element().key(), editable, ON_DOUBLE_CLICK, on_double);
        p.onKeyDown(on_key).style(style).children(move || content)
    })
}

/// Opens an edit of row `row`'s cell in column `key`, starting from `typed` or the column's value.
fn start_edit<R: Record>(grid: &Grid<R>, row: &RowAt, key: &str, typed: Option<String>) {
    let layout = grid.layout();
    let Some(at) = layout.at(key) else {
        return;
    };
    let column = &layout.columns[at];
    let Some((data, source)) = grid.row_data(row) else {
        return;
    };
    let value = match typed {
        Some(typed) => CellValue::Text(Cow::Owned(typed)),
        None => match &column.edit_value {
            Some(edit_value) => edit_value(&data, source).into_owned(),
            None => column.value_of(&data, source).into_owned(),
        },
    };
    let (order, index) = untrack(|| (grid.order.get(), grid.index.get()));
    let place = order.0.place_of(source).unwrap_or_default();
    grid.edit.set(Some(Edit { key: row.key.clone(), hash: row.hash, column: column.key.clone(), row: place, at, order, index, value, error: None }));
    focus(grid.editor_id());
}

/// What a commit moves focus to (`Blur`: nowhere, it went elsewhere).
#[derive(Clone, Copy, PartialEq)]
enum Move {
    To(DataGridEditMove),
    Blur,
}

/// Commits the cell's open edit, if `validate` takes it, then moves focus.
fn commit<R: Record>(grid: &Grid<R>, row: &RowAt, key: &str, step: Move) {
    let layout = grid.layout();
    let Some(at) = layout.at(key) else {
        return;
    };
    let column = &layout.columns[at];
    let open = untrack(|| grid.edit.get()).filter(|edit| edit.hash == row.hash && edit.column == column.key);
    let place = untrack(|| grid.place(row)).unwrap_or_default();
    if let Some(open) = open {
        let data = grid.row_data(row);
        let error = data.as_ref().and_then(|(data, source)| column.validate.as_ref().and_then(|validate| validate(&open.value, data, *source))).filter(|error| !error.is_empty());
        if let Some(error) = error {
            // Focus went elsewhere: the edit ends rather than stay open in a field without it.
            if step == Move::Blur {
                grid.edit.set(None);
                say(format!("{error}. Edit cancelled"), true);
                return;
            }
            if open.error.as_ref() != Some(&error) {
                say(error.clone(), true);
            }
            grid.edit.update(|edit| {
                if let Some(edit) = edit {
                    edit.error = Some(error);
                }
            });
            focus(grid.editor_id());
            return;
        }
        grid.edit.set(None);
        if let (Some(on_commit), Some((data, source))) = (&grid.on_commit, data) {
            on_commit.call(DataGridCommit { row: data, index: source, key: row.key.clone(), column: column.key.clone(), value: open.value.clone() });
        }
        say(format!("{} changed to {}", column.name(), open.value.text()), false);
    }
    let last = layout.columns.len() - 1;
    let count = grid.count();
    match step {
        Move::Blur => {}
        Move::To(DataGridEditMove::Down) => focus_cell(grid, &layout, place + 1, at),
        Move::To(DataGridEditMove::Up) => focus_cell(grid, &layout, place.saturating_sub(1), at),
        Move::To(DataGridEditMove::Next) => {
            if at < last {
                focus_cell(grid, &layout, place, at + 1)
            } else {
                focus_cell(grid, &layout, place + 1, if place + 1 < count { 0 } else { at })
            }
        }
        Move::To(DataGridEditMove::Previous) => {
            if at > 0 {
                focus_cell(grid, &layout, place, at - 1)
            } else {
                focus_cell(grid, &layout, place.saturating_sub(1), if place > 0 { last } else { at })
            }
        }
        Move::To(DataGridEditMove::Stay) => focus_cell(grid, &layout, place, at),
    }
}

fn cancel<R: Record>(grid: &Grid<R>, row: &RowAt, key: &str) {
    let layout = grid.layout();
    let Some(at) = layout.at(key) else {
        return;
    };
    let open = untrack(|| grid.edit.with(|edit| edit.as_ref().is_some_and(|edit| edit.hash == row.hash && edit.column == key)));
    if open {
        grid.edit.set(None);
        say("Edit cancelled".to_string(), false);
    }
    let place = untrack(|| grid.place(row)).unwrap_or_default();
    focus_cell(grid, &layout, place, at);
}

/// The open edit's field (its column's `editor`, else a text field) and its error.
fn editor<R: Record>(grid: &Rc<Grid<R>>, row: &RowAt, key: &str) -> Node {
    let Some(column) = grid.layout().column(key).cloned() else {
        return Node::empty();
    };
    let label = {
        let (grid, row, key) = (grid.clone(), row.clone(), key.to_string());
        move || {
            let name = grid.layout().column(&key).map_or_else(|| key.clone(), |column| column.name().to_string());
            format!("{name}, row {}", grid.source(&row).unwrap_or_default() + 1)
        }
    };
    let id = grid.editor_id();
    let hash = row.hash;
    let on_change: Rc<dyn Fn(CellValue<'static>)> = {
        let grid = grid.clone();
        Rc::new(move |value: CellValue<'static>| {
            grid.edit.update(|edit| {
                if let Some(edit) = edit.as_mut().filter(|edit| edit.hash == hash) {
                    edit.value = value;
                    edit.error = None;
                }
            });
        })
    };
    let done: Rc<dyn Fn(DataGridEditMove)> = {
        let (grid, row, key) = (grid.clone(), row.clone(), key.to_string());
        Rc::new(move |step| commit(&grid, &row, &key, Move::To(step)))
    };
    let stop: Rc<dyn Fn()> = {
        let (grid, row, key) = (grid.clone(), row.clone(), key.to_string());
        Rc::new(move || cancel(&grid, &row, &key))
    };
    let value = {
        let grid = grid.clone();
        move || grid.edit.with(|edit| edit.as_ref().map(|edit| edit.value.clone()).unwrap_or_default())
    };
    let error = {
        let grid = grid.clone();
        move || grid.edit.with(|edit| edit.as_ref().and_then(|edit| edit.error.clone()))
    };
    if let Some(custom) = &column.editor {
        let Some((data, index)) = grid.row_data(row) else {
            return Node::empty();
        };
        return custom(DataGridEditor {
            row: data,
            index,
            column: column.key.clone(),
            value: Rc::new(value),
            error: Rc::new(error),
            id,
            label: untrack(label),
            on_change,
            commit: done,
            cancel: stop,
        });
    }
    let field = {
        let (error_a, error_c) = (error.clone(), error.clone());
        let (on_change, done, stop) = (on_change.clone(), done.clone(), stop.clone());
        let (grid, row, key) = (grid.clone(), row.clone(), key.to_string());
        let style_grid = grid.clone();
        create(Input, move |p| {
            p.id(grid.part("-editor".to_string()))
                .value(move || value().text().into_owned())
                .aria(move || {
                    let error = error_a();
                    Aria { label: Some(label()), invalid: error.is_some().then_some(AriaToken::Flag(true)), description: error, ..Aria::default() }
                })
                .onChange(move |text: String| on_change(CellValue::Text(Cow::Owned(text))))
                .onEscape(move || stop())
                // Focus went elsewhere (a press on another cell): the edit commits there.
                .onBlur(move || commit(&grid, &row, &key, Move::Blur))
                .onKeyDown(move |key: String| {
                    let step = match key.as_str() {
                        "Enter" => DataGridEditMove::Down,
                        "ShiftEnter" => DataGridEditMove::Up,
                        "Tab" => DataGridEditMove::Next,
                        "ShiftTab" => DataGridEditMove::Previous,
                        _ => return,
                    };
                    done(step);
                })
                .style(move || {
                    let style = Style::new()
                        .with(StyleKey::Width, "100%")
                        .with(StyleKey::MinWidth, 0)
                        .with(StyleKey::Height, 32f64.min(style_grid.row_height() - 4.0))
                        .with(StyleKey::Padding, sides(Some(6.0), Some(6.0), None, None))
                        .with(StyleKey::FontSize, 13);
                    if error_c().is_some() { style.with(StyleKey::BorderColor, ThemeColor::Destructive) } else { style }
                })
        })
    };
    // The error shows under the cell, over the row below, or over the row above when no row below
    // is in view; the field already gives it to screen readers. Built as an error comes, it
    // follows the error's text and the grid's sizes in place.
    let popup = {
        let shown = {
            let error = error.clone();
            computed(move || error().is_some())
        };
        let (grid, row) = (grid.clone(), row.clone());
        let id = grid.part("-editor-error".to_string());
        move || {
            if !shown.get() {
                return None;
            }
            let (grid, row, id, error) = (grid.clone(), row.clone(), id.clone(), error.clone());
            let style = move || {
                let layout = grid.layout();
                let row_height = grid.row_height();
                let place = untrack(|| grid.place(&row)).unwrap_or_default();
                let below = layout.header_height() + (place as f64 + 2.0) * row_height - grid.scrolled(&layout) <= grid.list_height(&layout);
                let mut style = Style::new().with(StyleKey::Position, "absolute");
                style.set(if grid.rtl() { StyleKey::Right } else { StyleKey::Left }, 0);
                style.set(if below { StyleKey::Top } else { StyleKey::Bottom }, row_height - 2.0);
                style
                    .with(StyleKey::ZIndex, 1)
                    .with(StyleKey::Padding, sides(Some(6.0), Some(6.0), Some(3.0), Some(3.0)))
                    .with(StyleKey::Radius, 4)
                    .with(StyleKey::Background, ThemeColor::Destructive)
            };
            Some(untrack(|| {
                create(View, move |p| {
                    p.id(id).aria_hidden(true).style(style).children(move || {
                        create(Text, move |p| p.size(12).color("var(--destructive-foreground)").children(move || move || error().unwrap_or_default()))
                    })
                })
            }))
        }
    };
    (field, popup).into_node()
}

fn cell_key<R: Record>(grid: &Grid<R>, row: &RowAt, column_key: &str, pressed: &str) {
    let layout = grid.layout();
    let (Some(index), Some(at)) = (untrack(|| grid.place(row)), layout.at(column_key)) else {
        return;
    };
    let count = grid.count();
    let last_row = count.saturating_sub(1);
    let column = &layout.columns[at];
    // Shift with a moving key moves to the row as the key alone does, and selects from the anchor to it.
    let extend = |to: usize| {
        let place = to.min(last_row);
        focus_cell(grid, &layout, place, at);
        if grid.selecting() == Selecting::Multiple
            && let Some(target) = grid.row_at(place)
        {
            grid.select(&target, SelectionGesture::Extend);
        }
    };
    let page = grid.page();
    match mirrored_key(pressed, grid.rtl()).as_ref() {
        "ArrowLeft" => {
            if at > 0 {
                focus_cell(grid, &layout, index, at - 1);
            }
        }
        "ArrowRight" => focus_cell(grid, &layout, index, at + 1),
        "ArrowUp" => {
            if index == 0 {
                focus(grid.head_id(&column.key));
            } else {
                focus_cell(grid, &layout, index - 1, at);
            }
        }
        "ArrowDown" => focus_cell(grid, &layout, index + 1, at),
        "Home" => focus_cell(grid, &layout, index, 0),
        "End" => focus_cell(grid, &layout, index, layout.columns.len() - 1),
        "ModHome" => focus_cell(grid, &layout, 0, 0),
        "ModEnd" => focus_cell(grid, &layout, last_row, layout.columns.len() - 1),
        "PageUp" => focus_cell(grid, &layout, index.saturating_sub(page), at),
        "PageDown" => focus_cell(grid, &layout, index + page, at),
        "ShiftArrowUp" => extend(index.saturating_sub(1)),
        "ShiftArrowDown" => extend(index + 1),
        "ShiftPageUp" => extend(index.saturating_sub(page)),
        "ShiftPageDown" => extend(index + page),
        "ShiftHome" => extend(0),
        "ShiftEnd" => extend(last_row),
        "F2" => {
            let editable = grid.row_data(row).is_some_and(|(data, source)| column.editable.of(&data, source));
            if editable {
                start_edit(grid, row, column_key, None);
            }
        }
        "ModSpace" => grid.select(row, SelectionGesture::Toggle),
        "SelectAll" => grid.select(row, SelectionGesture::All),
        _ => {}
    }
}

/// Typing on an editable cell starts its edit with the text; elsewhere it goes to the next row
/// whose first column the text names, in the same column.
fn cell_type_ahead<R: Record>(grid: &Grid<R>, event: TypeAhead) {
    // Typed quickly the string runs on from the last one: what this key typed is what it added.
    let before = grid.typed.replace(Some(event.query.clone()));
    let Some((key, hash, column_key)) = grid.cell_at(&event.target) else {
        return;
    };
    let row = RowAt { key, hash };
    let layout = grid.layout();
    let Some(at) = layout.at(&column_key) else {
        return;
    };
    let column = &layout.columns[at];
    let editable = grid.row_data(&row).is_some_and(|(data, source)| column.editable.of(&data, source));
    if editable {
        let text = match &before {
            Some(before) if event.query.len() > before.len() && event.query.starts_with(before.as_str()) => event.query[before.len()..].to_string(),
            _ => event.query.clone(),
        };
        let open = untrack(|| grid.edit.with(|edit| edit.as_ref().is_some_and(|edit| edit.hash == hash && edit.column == column.key)));
        if !open {
            start_edit(grid, &row, &column_key, Some(text));
            return;
        }
        grid.edit.update(|edit| {
            if let Some(edit) = edit {
                edit.value = CellValue::Text(Cow::Owned(format!("{}{text}", edit.value.text())));
                edit.error = None;
            }
        });
        return;
    }
    let count = grid.count();
    let from = untrack(|| grid.place(&row));
    let found = untrack(|| {
        grid.order.with(|order| {
            crate::typeahead::type_ahead_match(&event.query, count, |place| row_name(grid, &layout, order.0.rows[place] as usize), from)
        })
    });
    if let Some(place) = found {
        focus_cell(grid, &layout, place, at);
    }
}

#[cfg(test)]
mod tests {
    use super::super::collection_selection::testing::shape;
    use super::{CellValue, DataGridColumn, DataGridEditMove, DataGridSort, ListKey, Record};
    use crate::event::{Keys, NO_POINTER, PointerDetails};
    use crate::prelude::*;
    use crate::style::{Style, StyleKey};
    use crate::testing::Headless;
    use serde_json::Value;
    use std::cell::RefCell;
    use std::rc::Rc;
    use tarve_native::host::{
        Click, Command, Control, DragDrop, DragStart, Escape, Event, Frequent, Key, Node as NativeNode, PointerEvent, Target, TextValue, TreeMutation, TypeAhead,
    };
    use tarve_style::StyleValue;

    // `record!`'s options setters go unused here.
    #[allow(dead_code)]
    mod person {
        record! {
            pub struct Person {
                pub id: f64,
                pub name: String,
                pub age: f64,
            }
        }
    }
    use person::Person;

    type Log<T> = Rc<RefCell<Vec<T>>>;

    fn people() -> Vec<Person> {
        [(1.0, "Ann", 30.0), (2.0, "Bob", 40.0), (3.0, "Cy", 50.0)].map(|(id, name, age)| Person { id, name: name.into(), age }).to_vec()
    }

    fn many(count: usize) -> Vec<Person> {
        (0..count).map(|index| Person { id: index as f64 + 1.0, name: format!("P{}", index + 1), age: index as f64 }).collect()
    }

    fn numbers(keys: &[ListKey]) -> Vec<f64> {
        keys.iter().map(|key| if let ListKey::Number(number) = key { *number } else { f64::NAN }).collect()
    }

    fn direction(rtl: bool) -> Style {
        Style::new().with(StyleKey::TextDirection, if rtl { "rtl" } else { "ltr" })
    }

    /// What the grid asked native for beyond its nodes: focus, announcements, nodes created.
    #[derive(Default)]
    struct Seen {
        focused: Vec<String>,
        said: Vec<String>,
        created: Vec<String>,
    }

    impl Seen {
        fn take(&mut self, app: &mut Headless) {
            fn ids(node: &NativeNode, out: &mut Vec<String>) {
                out.push(node.id.clone());
                for child in &node.children {
                    ids(child, out);
                }
            }
            for command in app.commands() {
                match command {
                    Command::Focus { id, .. } => self.focused.push(id),
                    Command::Announce { text, .. } => self.said.push(text),
                    Command::Mutate { mutations } => {
                        // Native applies a batch's removes after its creates, and refuses a node
                        // created while one of its id is there.
                        let mut created = Vec::new();
                        let mut removed = Vec::new();
                        for mutation in mutations {
                            match mutation {
                                TreeMutation::Create { node } => ids(&node, &mut created),
                                TreeMutation::Remove { id } => removed.push(id),
                                _ => {}
                            }
                        }
                        assert!(!created.iter().any(|id| removed.contains(id)), "one batch removes and creates a node of one id: {created:?} {removed:?}");
                        self.created.extend(created);
                    }
                    _ => {}
                }
            }
        }

        fn send(&mut self, app: &mut Headless, event: Event) {
            app.send(event, false);
            self.take(app);
        }

        fn key(&mut self, app: &mut Headless, id: &str, pressed: &str) {
            self.send(app, Event::Key(Key::new(id, pressed)));
        }

        fn click(&mut self, app: &mut Headless, id: &str, pointer: Option<PointerDetails>) {
            self.send(app, Event::Click(Click { id: id.into(), index: None, pointer }));
        }

        fn change(&mut self, app: &mut Headless, id: &str, value: &str) {
            self.send(app, Event::Change(TextValue { id: id.into(), value: value.into(), edits: None }));
        }

        fn typed(&mut self, app: &mut Headless, query: &str, target: &str) {
            let holder = holder(app);
            self.send(app, Event::TypeAhead(TypeAhead { id: holder, query: query.into(), target: target.into() }));
        }

        fn scroll(&mut self, app: &mut Headless, id: &str, offset: f64, max: f64) {
            let scroll = Frequent::Scroll { id: id.into(), offset, max, offset_x: 0.0, offset_y: offset, max_x: 0.0, max_y: max, source: "user" };
            self.send(app, Event::Frequent(scroll));
        }
    }

    fn modified(keys: Keys) -> Option<PointerDetails> {
        Some(PointerDetails { keys, ..NO_POINTER })
    }

    fn control(app: &mut Headless, id: &str) -> Control {
        *app.node(id).unwrap_or_else(|| panic!("no node {id}")).extra().control.clone().expect("a control")
    }

    fn find(node: &Value, id: &str) -> Option<Value> {
        if node["id"] == id {
            return Some(node.clone());
        }
        node["children"].as_array()?.iter().find_map(|child| find(child, id))
    }

    fn json(app: &mut Headless, id: &str) -> Value {
        find(&app.document()["root"], id).unwrap_or_else(|| panic!("no node {id}"))
    }

    /// The node that takes type-ahead, as native finds the one holding the focus.
    fn holder(app: &mut Headless) -> String {
        fn first(node: &Value) -> Option<String> {
            if node["reportTypeAhead"] == true {
                return node["id"].as_str().map(str::to_string);
            }
            node["children"].as_array()?.iter().find_map(first)
        }
        first(&app.document()["root"]).expect("a node takes type-ahead")
    }

    /// The keys of the rows mounted with ids `{grid}-row-{key}`, in the order they show.
    fn row_keys(app: &mut Headless, grid: &str) -> Vec<String> {
        fn walk(node: &Value, prefix: &str, out: &mut Vec<String>) {
            if let Some(key) = node["id"].as_str().and_then(|id| id.strip_prefix(prefix)).filter(|key| key.chars().all(|c| c.is_ascii_digit())) {
                out.push(key.to_string());
            }
            for child in node["children"].as_array().into_iter().flatten() {
                walk(child, prefix, out);
            }
        }
        let mut out = Vec::new();
        walk(&app.document()["root"], &format!("{grid}-row-"), &mut out);
        out
    }

    #[test]
    fn it_filters_and_sorts_here_and_keeps_its_selection_controlled() {
        #[allow(dead_code)]
        mod scored {
            record! {
                pub struct Scored {
                    pub id: f64,
                    pub name: String,
                    pub score: f64,
                }
            }
        }
        use scored::Scored;
        let selections: Log<Vec<f64>> = Rc::default();
        let sorts: Log<Option<DataGridSort>> = Rc::default();
        let (chosen, sorted) = (selections.clone(), sorts.clone());
        let mut app = Headless::new(
            move || {
                let (chosen, sorted) = (chosen.clone(), sorted.clone());
                let rows = [(1.0, "Zulu", 2.0), (2.0, "Alpha", 3.0), (3.0, "Beta", 1.0)].map(|(id, name, score)| Scored { id, name: name.into(), score }).to_vec();
                view! {
                    <DataGrid<Scored> id="grid" rows={rows} rowKey={|row: &Scored, _| row.id} height={158} rowHeight={40}
                        filter="a" sort={DataGridSort::new("name", "asc")} selectionMode="multiple" selectedKeys={[3]}
                        onSelectionChange={move |keys| chosen.borrow_mut().push(numbers(&keys))} onSortChange={move |sort| sorted.borrow_mut().push(sort)}
                        columns={[{ key: "name", header: "Name", sortable: true }, { key: "score", header: "Score", sortable: true }]} />
                }
            },
            None,
        );
        assert_eq!(control(&mut app, "grid").role, "grid");
        assert!(!json(&mut app, "grid")["style"]["background"].is_null());
        assert_eq!(json(&mut app, "grid-header")["style"]["background"], "#00000000");
        assert_eq!(row_keys(&mut app, "grid"), ["2", "3"]);
        let row = control(&mut app, "grid-row-3");
        assert_eq!((row.role.as_str(), row.group.as_str(), row.selected), ("option", "grid", Some(true)));
        assert_eq!(json(&mut app, "grid-row-3")["rovingGroup"], "grid");
        assert_eq!(control(&mut app, "grid-sort-name").sort_direction, "ascending");
        let focus = &json(&mut app, "grid-sort-name")["style"]["focus"];
        assert_eq!((focus["outlineWidth"].as_f64(), focus["outlineStyle"].as_str()), (Some(0.0), Some("none")));
        let mut seen = Seen::default();
        seen.click(&mut app, "grid-row-3", modified(Keys { ctrl: true, ..Keys::default() }));
        assert_eq!(*selections.borrow(), [Vec::<f64>::new()]);
        seen.click(&mut app, "grid-sort-name", None);
        assert_eq!(*sorts.borrow(), [Some(DataGridSort::new("name", "desc"))]);

        drop(app);
        let mut inert = Headless::new(|| view! { <DataGrid<Person> id="inert-grid" rows={people()} rowKey={|row: &Person, _| row.id} columns={[{ key: "name", header: "Name" }]} /> }, None);
        let row = control(&mut inert, "inert-grid-row-1");
        assert_eq!((row.role.as_str(), row.label.as_str(), row.group.as_str(), row.selected), ("row", "Row 1", "inert-grid", None));
        assert_eq!(json(&mut inert, "inert-grid-row-1")["rovingGroup"], "inert-grid");
    }

    #[test]
    #[should_panic(expected = "DataGrid sort must reference a sortable column")]
    fn its_sort_names_a_sortable_column() {
        let _app = Headless::new(
            || view! { <DataGrid<Person> rows={people()} rowKey={|row: &Person, _| row.id} sort={DataGridSort::new("age", "asc")} columns={[{ key: "age", header: "Age" }]} /> },
            None,
        );
    }

    #[test]
    fn a_key_given_as_a_field_reads_it_directly_and_a_value_or_renderer_takes_any_name() {
        use crate::__private::{Field, HasField, key};
        #[derive(Clone)]
        struct Direct {
            id: f64,
            name: String,
        }
        // By name it reads something else: a cell showing the name read the field.
        impl Record for Direct {
            fn field(&self, key: &str) -> CellValue<'_> {
                if key == "name" { "by name".into() } else { CellValue::None }
            }
        }
        impl HasField<{ key("name") }> for Direct {
            type Value = String;
            fn get(&self) -> &String {
                &self.name
            }
        }
        fn valued(_: &Direct, _: usize) -> CellValue<'_> {
            "valued".into()
        }
        fn texts(node: &Value, out: &mut Vec<String>) {
            if let Some(text) = node["text"].as_str().filter(|text| !text.is_empty()) {
                out.push(text.to_string());
            }
            for child in node["children"].as_array().into_iter().flatten() {
                texts(child, out);
            }
        }
        let rows = || vec![Direct { id: 1.0, name: "Ann".into() }];
        let shown = |build: Box<dyn Fn() -> Node>| {
            let mut app = Headless::new(build, None);
            let mut out = Vec::new();
            texts(&json(&mut app, "g-row-1"), &mut out);
            out
        };
        let field = shown(Box::new(move || view! { <DataGrid<Direct> id="g" rows={rows()} rowKey={|row: &Direct, _| row.id} columns={[{ key: "name", header: "Name" }]} /> }));
        let named = shown(Box::new(move || {
            let name = String::from("name");
            view! { <DataGrid<Direct> id="g" rows={rows()} rowKey={|row: &Direct, _| row.id} columns={[{ key: name, header: "Name" }]} /> }
        }));
        let both = shown(Box::new(move || {
            let column = DataGridColumn::<Direct>::new("", "Name").key(Field::<{ key("name") }>("name")).value(valued);
            view! { <DataGrid<Direct> id="g" rows={rows()} rowKey={|row: &Direct, _| row.id} columns={vec![column]} /> }
        }));
        fn open(row: &Direct, _: usize) -> Node {
            view! { <Text>{format!("open {}", row.name)}</Text> }
        }
        let rendered = shown(Box::new(move || {
            let column = DataGridColumn::<Direct>::new("open", "").render(open);
            view! { <DataGrid<Direct> id="g" rows={rows()} rowKey={|row: &Direct, _| row.id} columns={vec![column]} /> }
        }));
        let given = shown(Box::new(move || view! { <DataGrid<Direct> id="g" rows={rows()} rowKey={|row: &Direct, _| row.id} columns={[{ key: "label", header: "", value: valued }]} /> }));
        assert_eq!(
            (field, named, both, rendered, given),
            (vec!["Ann".to_string()], vec!["by name".to_string()], vec!["valued".to_string()], vec!["open Ann".to_string()], vec!["valued".to_string()])
        );
    }

    #[test]
    fn rows_show_in_sort_and_filter_order_as_they_change() {
        let names = ["item10", "Item2", "beta", "item1", "Alpha"];
        for by_value in [true, false] {
            let rows = signal(names.iter().enumerate().map(|(id, name)| Person { id: id as f64, name: name.to_string(), age: 0.0 }).collect::<Vec<_>>());
            let filter = signal(String::new());
            let mut app = Headless::new(
                move || {
                    let column = DataGridColumn::<Person>::new("name", "Name").sortable(true);
                    let column = if by_value { column.value(|row: &Person, _| (&row.name).into()) } else { column.compare(|a: &Person, b: &Person| super::collate(&crate::typeahead::fold_name(&a.name), &crate::typeahead::fold_name(&b.name))) };
                    view! {
                        <DataGrid<Person> id="grid" rows={rows} rowKey={|row: &Person, _| row.id} height={400} rowHeight={40}
                            filter={filter} sort={DataGridSort::new("name", "asc")} columns={vec![column]} />
                    }
                },
                None,
            );
            let shown = |app: &mut Headless| -> Vec<String> {
                let keys = row_keys(app, "grid");
                rows.with(|rows| keys.iter().map(|key| rows.iter().find(|row| row.id.to_string() == *key).unwrap().name.clone()).collect())
            };
            assert_eq!(shown(&mut app), ["Alpha", "beta", "item1", "Item2", "item10"]);
            rows.update(|rows| rows[2].name = "zeta".into());
            app.advance(std::time::Duration::ZERO);
            assert_eq!(shown(&mut app), ["Alpha", "item1", "Item2", "item10", "zeta"]);
            rows.update(|rows| rows[0] = Person { id: 7.0, name: "aardvark".into(), age: 0.0 });
            app.advance(std::time::Duration::ZERO);
            assert_eq!(shown(&mut app), ["aardvark", "Alpha", "item1", "Item2", "zeta"]);
            filter.set("item".into());
            app.advance(std::time::Duration::ZERO);
            assert_eq!(shown(&mut app), ["item1", "Item2"]);
            rows.update(|rows| rows[4].name = "item0".into());
            app.advance(std::time::Duration::ZERO);
            assert_eq!(shown(&mut app), ["item0", "item1", "Item2"]);
        }
    }

    #[test]
    fn equal_rows_keep_their_source_order_either_way() {
        for direction in ["asc", "desc"] {
            let rows: Vec<Person> = [2.0, 1.0, 1.0].iter().enumerate().map(|(id, age)| Person { id: id as f64, name: String::new(), age: *age }).collect();
            let mut app = Headless::new(
                move || {
                    view! {
                        <DataGrid<Person> id="grid" rows={rows.clone()} rowKey={|row: &Person, _| row.id} height={400} rowHeight={40}
                            sort={DataGridSort::new("age", direction)} columns={[{ key: "age", header: "Age", sortable: true }]} />
                    }
                },
                None,
            );
            let want = if direction == "asc" { ["1", "2", "0"] } else { ["0", "1", "2"] };
            assert_eq!(row_keys(&mut app, "grid"), want, "{direction}");
        }
    }

    #[test]
    fn multiple_selection_reports_each_press_or_key_once() {
        let selected = signal(Vec::<f64>::new());
        let changes: Log<Vec<f64>> = Rc::default();
        let seen_changes = changes.clone();
        let mut app = Headless::new(
            move || {
                let seen_changes = seen_changes.clone();
                let rows: Vec<Person> = (1..=4).map(|id| Person { id: id as f64, name: format!("Row {id}"), age: 0.0 }).collect();
                view! {
                    <DataGrid<Person> id="g" rows={rows} rowKey={|row: &Person, _| row.id} height={400} rowHeight={40}
                        selectionMode="multiple" selectedKeys={selected}
                        onSelectionChange={move |keys| { let keys = numbers(&keys); seen_changes.borrow_mut().push(keys.clone()); selected.set(keys); }}
                        columns={[{ key: "name", header: "Name" }]} />
                }
            },
            None,
        );
        let mut seen = Seen::default();
        seen.click(&mut app, "g-row-2", None);
        seen.click(&mut app, "g-row-4", modified(Keys { shift: true, ..Keys::default() }));
        seen.click(&mut app, "g-row-3", modified(Keys { ctrl: true, ..Keys::default() }));
        seen.key(&mut app, "g-row-1", "ShiftHome");
        seen.key(&mut app, "g-row-1", "ModSpace");
        seen.key(&mut app, "g-row-1", "SelectAll");
        seen.click(&mut app, "g-row-4", None);
        let want: [&[f64]; 7] = [&[2.0], &[2.0, 3.0, 4.0], &[2.0, 4.0], &[1.0, 2.0, 3.0], &[2.0, 3.0], &[1.0, 2.0, 3.0, 4.0], &[4.0]];
        assert_eq!(*changes.borrow(), want.map(<[f64]>::to_vec));
        assert_eq!(control(&mut app, "g-row-4").selected, Some(true));
        assert_eq!(control(&mut app, "g-row-1").selected, Some(false));
        drop(app);

        for (mode, multiselectable) in [("multiple", true), ("single", false)] {
            let mut fixed = Headless::new(
                move || view! { <DataGrid<Person> id="g" rows={people()} rowKey={|row: &Person, _| row.id} selectionMode={mode} selectedKeys={[2]} columns={[{ key: "name", header: "Name" }]} /> },
                None,
            );
            assert_eq!(control(&mut fixed, "g").multiselectable, multiselectable);
            assert_eq!(control(&mut fixed, "g-row-2").selected, Some(true));
        }
    }

    #[test]
    fn type_ahead_goes_to_the_next_row_its_first_column_names_scrolling_an_unmounted_one_into_view() {
        let offset = signal(0.0);
        let offsets: Log<f64> = Rc::default();
        let scrolled = offsets.clone();
        let mut app = Headless::new(
            move || {
                let scrolled = scrolled.clone();
                let rows: Vec<Person> = (0..100).map(|id| Person { id: id as f64, name: if id == 80 { "Émile".into() } else { format!("item {id}") }, age: 0.0 }).collect();
                view! {
                    <DataGrid<Person> id="g" rows={rows} rowKey={|row: &Person, _| row.id} height={200} rowHeight={40}
                        offset={offset} onScroll={move |next, _, _| { scrolled.borrow_mut().push(next); offset.set(next); }}
                        columns={[{ key: "name", header: "Name" }, { key: "id", header: "Id" }]} />
                }
            },
            None,
        );
        assert!(app.node("g-row-80").is_none());
        let holder = holder(&mut app);
        app.commands();
        app.send(Event::TypeAhead(TypeAhead { id: holder, query: "e".into(), target: "g-row-0".into() }), false);
        let commands = app.commands();
        let focus_at = commands.iter().position(|command| matches!(command, Command::Focus { id, .. } if id == "g-row-80")).expect("focus went to row 80");
        assert!(commands[..focus_at].iter().any(|command| format!("{command:?}").contains("\"g-row-80\"")), "the row is sent before the focus that goes to it");
        let offsets = offsets.borrow();
        assert_eq!(offsets.len(), 1);
        assert!(offsets[0] <= 80.0 * 40.0 && offsets[0] + 200.0 >= 81.0 * 40.0, "{offsets:?}");
    }

    #[test]
    fn a_resizable_header_resizes_by_ten_pixels_with_ctrl_arrows_within_its_bounds_mirrored_right_to_left() {
        for (rtl, wider, narrower) in [(false, "WordRight", "WordLeft"), (true, "WordLeft", "WordRight")] {
            let width = signal(100.0);
            let resizes: Log<(String, f64)> = Rc::default();
            let log = resizes.clone();
            let mut app = Headless::new(
                move || {
                    let log = log.clone();
                    let columns = move || {
                        vec![
                            DataGridColumn::<Person>::new("name", "Name").width(StyleValue::from(width.get())).resizable(true).minWidth(85.0).maxWidth(115.0),
                            DataGridColumn::new("age", "Age"),
                        ]
                    };
                    view! {
                        <DataGrid<Person> id="g" rows={people()} rowKey={|row: &Person, _| row.id} style={direction(rtl)}
                            onColumnResize={move |column, next| { log.borrow_mut().push((column, next)); width.set(next); }} columns={columns} />
                    }
                },
                None,
            );
            let mut seen = Seen::default();
            for pressed in [wider, wider, wider, narrower, narrower, narrower, narrower] {
                seen.key(&mut app, "g-head-name", pressed);
            }
            assert_eq!(*resizes.borrow(), [110.0, 115.0, 105.0, 95.0, 85.0].map(|px| ("name".to_string(), px)));
            assert_eq!(seen.said, [110, 115, 115, 105, 95, 85, 85].map(|px| format!("Name column, {px} pixels wide")));
            assert_eq!(json(&mut app, "g-head-name")["style"]["width"].as_f64(), Some(85.0), "the header, built again, is on screen");
        }
    }

    #[test]
    fn dragging_an_edge_resizes_from_where_the_drag_began_cancel_puts_it_back_and_a_drop_says_the_width() {
        for (rtl, widths) in [(false, [130.0, 48.0, 100.0, 120.0]), (true, [70.0, 200.0, 100.0, 80.0])] {
            let width = signal(100.0);
            let resizes: Log<f64> = Rc::default();
            let log = resizes.clone();
            let mut app = Headless::new(
                move || {
                    let log = log.clone();
                    let columns = move || vec![DataGridColumn::<Person>::new("name", "Name").width(StyleValue::from(width.get())).resizable(true), DataGridColumn::new("age", "Age")];
                    view! {
                        <DataGrid<Person> id="g" rows={people()} rowKey={|row: &Person, _| row.id} style={direction(rtl)}
                            onColumnResize={move |_, next| { log.borrow_mut().push(next); width.set(next); }} columns={columns} />
                    }
                },
                None,
            );
            let mut seen = Seen::default();
            let id = "g-resize-name";
            let drag = |x: f64| Event::Frequent(Frequent::DragMove { id: id.into(), x, y: 10.0, over: None });
            seen.send(&mut app, Event::DragStart(DragStart { id: id.into(), x: 300.0, y: 10.0 }));
            seen.send(&mut app, drag(330.0));
            // Past the column's 48 px minimum one way.
            seen.send(&mut app, drag(200.0));
            seen.send(&mut app, Event::DragCancel(Target::new(id)));
            seen.send(&mut app, Event::DragStart(DragStart { id: id.into(), x: 300.0, y: 10.0 }));
            seen.send(&mut app, drag(320.0));
            seen.send(&mut app, Event::Drop(DragDrop { id: id.into(), target: None, x: 320.0, y: 10.0 }));
            assert_eq!(*resizes.borrow(), widths);
            assert_eq!(seen.said, ["Name column, 100 pixels wide".to_string(), format!("Name column, {} pixels wide", widths[3])]);
        }
    }

    #[test]
    fn reorderable_columns_move_by_keys_or_a_drag_among_the_columns_frozen_as_they_are() {
        for (rtl, right, left) in [(false, "ShiftArrowRight", "ShiftArrowLeft"), (true, "ShiftArrowLeft", "ShiftArrowRight")] {
            fn column(key: &str) -> DataGridColumn<Person> {
                let base = DataGridColumn::<Person>::new(key, key.to_uppercase());
                match key {
                    "start" => base.header("Start").width(StyleValue::from(60.0)).frozen("start").value(|row: &Person, _| CellValue::from(row.id)),
                    "end" => base.header("End").width(StyleValue::from(60.0)).frozen("end").value(|row: &Person, _| CellValue::from(row.id)),
                    "b" => base.reorderable(true).value(|row: &Person, _| CellValue::from(&row.name)),
                    "c" => base.reorderable(true).value(|row: &Person, _| CellValue::from(row.age)),
                    _ => base.reorderable(true).value(|row: &Person, _| CellValue::from(row.id)),
                }
            }
            // Frozen columns show first and last, whatever their place in `columns`.
            let order = signal(["end", "b", "start", "c", "d"].map(String::from).to_vec());
            let changes: Log<Vec<String>> = Rc::default();
            let log = changes.clone();
            let mut app = Headless::new(
                move || {
                    let log = log.clone();
                    let columns = move || order.with(|order| order.iter().map(|key| column(key)).collect::<Vec<_>>());
                    view! {
                        <DataGrid<Person> id="g" rows={people()} rowKey={|row: &Person, _| row.id} style={direction(rtl)}
                            onColumnReorder={move |next: Vec<String>| { log.borrow_mut().push(next.clone()); order.set(next); }} columns={columns} />
                    }
                },
                None,
            );
            let mut seen = Seen::default();
            seen.key(&mut app, "g-head-b", right);
            seen.key(&mut app, "g-head-b", right);
            // Into a frozen column's place: no move.
            seen.key(&mut app, "g-head-b", right);
            seen.key(&mut app, "g-head-c", left);
            let start = |id: &str| Event::DragStart(DragStart { id: id.into(), x: 10.0, y: 10.0 });
            let over = |id: &str, target: &str| Event::Frequent(Frequent::DragMove { id: id.into(), x: 5.0, y: 10.0, over: Some(target.into()) });
            let drop = |id: &str, target: &str| Event::Drop(DragDrop { id: id.into(), target: Some(target.into()), x: 5.0, y: 10.0 });
            seen.send(&mut app, start("g-head-d"));
            seen.send(&mut app, over("g-head-d", "g-head-c"));
            seen.send(&mut app, drop("g-head-d", "g-head-c"));
            seen.send(&mut app, start("g-head-d"));
            seen.send(&mut app, drop("g-head-d", "g-head-end"));
            seen.send(&mut app, start("g-head-b"));
            seen.send(&mut app, over("g-head-b", "g-head-d"));
            seen.send(&mut app, Event::DragCancel(Target::new("g-head-b")));
            let want: [[&str; 5]; 3] = [["start", "c", "b", "d", "end"], ["start", "c", "d", "b", "end"], ["start", "d", "c", "b", "end"]];
            assert_eq!(*changes.borrow(), want.map(|keys| keys.map(String::from).to_vec()), "rtl {rtl}");
            assert_eq!(seen.said, ["B column moved to position 3 of 5", "B column moved to position 4 of 5", "D column moved to position 2 of 5"]);
        }
    }

    fn age_check(value: &CellValue<'static>, _: &Person, _: usize) -> Option<String> {
        let text = value.text();
        (text.is_empty() || !text.chars().all(|c| c.is_ascii_digit())).then(|| "Age must be a whole number".to_string())
    }

    fn takes_all(_: &CellValue<'static>, _: &Person, _: usize) -> Option<String> {
        Some(String::new())
    }

    fn age_text(row: &Person, _: usize) -> CellValue<'_> {
        CellValue::from(row.age.to_string())
    }

    fn not_second(row: &Person, _: usize) -> bool {
        row.id != 2.0
    }

    fn bob(row: &Person, _: usize) -> bool {
        row.name == "Bob"
    }

    #[test]
    fn an_editable_cell_edits_from_f2_enter_a_double_click_or_typing_and_commits_or_cancels() {
        let rows = signal(people());
        let commits: Log<(f64, String, String)> = Rc::default();
        let log = commits.clone();
        let mut app = Headless::new(
            move || {
                let log = log.clone();
                let on_commit = move |commit: super::DataGridCommit<Person>| {
                    log.borrow_mut().push((numbers(std::slice::from_ref(&commit.key))[0], commit.column.clone(), commit.value.text().into_owned()));
                    let text = commit.value.text().into_owned();
                    rows.update(|rows| match commit.column.as_str() {
                        "name" => rows[commit.index].name = text,
                        _ => rows[commit.index].age = text.parse().unwrap_or_default(),
                    });
                };
                view! {
                    <DataGrid<Person> id="g" rows={rows} rowKey={|row: &Person, _| row.id} onCommit={on_commit} columns={[
                        { key: "name", header: "Name", editable: true },
                        { key: "age", header: "Age", editable: true, editValue: age_text, validate: age_check },
                        { key: "id", header: "Id" },
                    ]} />
                }
            },
            None,
        );
        let mut seen = Seen::default();
        seen.key(&mut app, "g-cell-1-name", "F2");
        seen.change(&mut app, "g-editor", "Annie");
        seen.key(&mut app, "g-editor", "Enter");
        // Enter on a cell is a click from the keyboard (no click count).
        seen.click(&mut app, "g-cell-2-name", None);
        seen.change(&mut app, "g-editor", "Robert");
        seen.send(&mut app, Event::Escape(Escape { target: Some("g-editor".into()) }));
        seen.typed(&mut app, "x", "g-cell-3-age");
        seen.key(&mut app, "g-editor", "Enter");
        seen.change(&mut app, "g-editor", "51");
        seen.key(&mut app, "g-editor", "Tab");
        seen.send(&mut app, Event::DoubleClick(PointerEvent { id: "g-cell-2-age".into(), details: PointerDetails { click_count: 2, ..NO_POINTER } }));
        seen.key(&mut app, "g-editor", "ShiftTab");
        seen.key(&mut app, "g-cell-1-id", "F2");
        let want = [(1.0, "name", "Annie"), (3.0, "age", "51"), (2.0, "age", "40")];
        assert_eq!(*commits.borrow(), want.map(|(key, column, value)| (key, column.to_string(), value.to_string())));
        assert_eq!(rows.with(|rows| rows.iter().map(|row| row.name.clone()).collect::<Vec<_>>()), ["Annie", "Bob", "Cy"]);
        assert_eq!(
            seen.focused,
            ["g-editor", "g-cell-2-name", "g-editor", "g-cell-2-name", "g-editor", "g-editor", "g-cell-3-id", "g-editor", "g-cell-2-name"]
        );
        assert_eq!(seen.said, ["Name changed to Annie", "Edit cancelled", "Age must be a whole number", "Age changed to 51", "Age changed to 40"]);
    }

    #[test]
    fn a_columns_editor_renders_the_edit_and_its_commit_and_cancel_end_it() {
        let commits: Log<CellValue<'static>> = Rc::default();
        let log = commits.clone();
        let mut app = Headless::new(
            move || {
                let log = log.clone();
                let editor = |edit: super::DataGridEditor<Person>| {
                    let (value, on_change, commit, cancel) = (edit.value.clone(), edit.on_change.clone(), edit.commit.clone(), edit.cancel.clone());
                    view! {
                        <Input id={edit.id.clone()} aria-label={edit.label.clone()} value={move || value().text().into_owned()}
                            onChange={move |text: String| on_change(CellValue::Number(text.parse().unwrap_or(f64::NAN)))}
                            onKeyDown={move |key: String| if key == "Enter" { commit(DataGridEditMove::Down) } else if key == "Delete" { cancel() }} />
                    }
                };
                view! {
                    <DataGrid<Person> id="g" rows={people()} rowKey={|row: &Person, _| row.id} onCommit={move |commit: super::DataGridCommit<Person>| log.borrow_mut().push(commit.value)}
                        columns={[{ key: "age", header: "Age", editable: not_second, editor: editor }]} />
                }
            },
            None,
        );
        let mut seen = Seen::default();
        seen.key(&mut app, "g-cell-1-age", "F2");
        seen.change(&mut app, "g-editor", "31");
        seen.key(&mut app, "g-editor", "Enter");
        // Not editable for this row.
        seen.key(&mut app, "g-cell-2-age", "F2");
        seen.key(&mut app, "g-cell-3-age", "F2");
        seen.key(&mut app, "g-editor", "Delete");
        assert_eq!(*commits.borrow(), [CellValue::Number(31.0)]);
        assert_eq!(seen.focused, ["g-editor", "g-cell-2-age", "g-editor", "g-cell-3-age"]);
    }

    #[test]
    fn cells_move_focus_with_arrows_home_end_and_pages_mirrored_right_to_left_and_shift_extends_the_selection() {
        for (rtl, forward) in [(false, "ArrowRight"), (true, "ArrowLeft")] {
            let selected = signal(Vec::<f64>::new());
            let changes: Log<Vec<f64>> = Rc::default();
            let log = changes.clone();
            let mut app = Headless::new(
                move || {
                    let log = log.clone();
                    view! {
                        <DataGrid<Person> id="g" rows={many(10)} rowKey={|row: &Person, _| row.id} height={200} rowHeight={40} style={direction(rtl)}
                            selectionMode="multiple" selectedKeys={selected}
                            onSelectionChange={move |keys| { let keys = numbers(&keys); log.borrow_mut().push(keys.clone()); selected.set(keys); }}
                            columns={[{ key: "name", header: "Name", editable: true }, { key: "age", header: "Age" }, { key: "id", header: "Id" }]} />
                    }
                },
                None,
            );
            let mut seen = Seen::default();
            seen.key(&mut app, "g-cell-1-age", forward);
            seen.key(&mut app, "g-cell-1-age", "ArrowDown");
            seen.key(&mut app, "g-cell-1-age", "ArrowUp");
            seen.key(&mut app, "g-head-age", "ArrowDown");
            seen.key(&mut app, "g-cell-1-age", "End");
            seen.key(&mut app, "g-cell-1-age", "Home");
            // The 162 px of rows under the header hold four whole ones: a page.
            seen.key(&mut app, "g-cell-1-name", "PageDown");
            seen.click(&mut app, "g-cell-2-name", Some(PointerDetails { click_count: 1, ..NO_POINTER }));
            seen.key(&mut app, "g-cell-2-name", "ShiftArrowDown");
            seen.key(&mut app, "g-cell-3-name", "ModSpace");
            assert_eq!(seen.focused, ["g-cell-1-id", "g-cell-2-age", "g-head-age", "g-cell-1-age", "g-cell-1-id", "g-cell-1-name", "g-cell-5-name", "g-cell-3-name"], "rtl {rtl}");
            assert_eq!(*changes.borrow(), [vec![2.0], vec![2.0, 3.0], vec![2.0]]);
        }
    }

    #[test]
    fn ctrl_home_and_ctrl_end_go_to_the_first_and_last_cell() {
        let offset = signal(0.0);
        let mut app = Headless::new(
            move || {
                view! {
                    <DataGrid<Person> id="g" rows={many(20)} rowKey={|row: &Person, _| row.id} height={200} rowHeight={40}
                        offset={offset} onScroll={move |next, _, _| offset.set(next)}
                        columns={[{ key: "name", header: "Name", editable: true }, { key: "age", header: "Age" }, { key: "id", header: "Id" }]} />
                }
            },
            None,
        );
        let mut seen = Seen::default();
        seen.key(&mut app, "g-cell-5-age", "ModEnd");
        seen.key(&mut app, "g-cell-20-id", "ModHome");
        assert_eq!(seen.focused, ["g-cell-20-id", "g-cell-1-name"]);
    }

    #[test]
    fn an_editable_grid_tells_screen_readers_its_size_rows_columns_and_read_only_cells() {
        let mut app = Headless::new(
            || view! { <DataGrid<Person> id="g" rows={people()} rowKey={|row: &Person, _| row.id} columns={[{ key: "name", header: "Name", editable: true }, { key: "age", header: "Age" }]} /> },
            None,
        );
        let grid = json(&mut app, "g");
        assert_eq!((grid["aria"]["rowCount"].as_f64(), grid["aria"]["colCount"].as_f64()), (Some(4.0), Some(2.0)));
        assert_eq!(control(&mut app, "g-header").role, "row");
        assert_eq!(json(&mut app, "g-header")["aria"]["rowIndex"].as_f64(), Some(1.0));
        let head = control(&mut app, "g-head-age");
        assert_eq!((head.role.as_str(), head.label.as_str()), ("columnheader", "Age"));
        assert_eq!(json(&mut app, "g-row-2")["aria"]["rowIndex"].as_f64(), Some(3.0));
        assert_eq!(control(&mut app, "g-cell-2-age").role, "gridcell");
        let cell = json(&mut app, "g-cell-2-age");
        assert_eq!((cell["aria"]["colIndex"].as_f64(), cell["aria"]["readOnly"].as_bool()), (Some(2.0), Some(true)));
        assert_ne!(json(&mut app, "g-cell-2-name")["aria"]["readOnly"], true);
    }

    #[test]
    fn an_edit_started_by_typing_takes_what_that_key_typed_alone() {
        let commits: Log<(f64, String, String)> = Rc::default();
        let log = commits.clone();
        let mut app = Headless::new(
            move || {
                let log = log.clone();
                view! {
                    <DataGrid<Person> id="g" rows={people()} rowKey={|row: &Person, _| row.id}
                        onCommit={move |commit: super::DataGridCommit<Person>| log.borrow_mut().push((numbers(std::slice::from_ref(&commit.key))[0], commit.column.clone(), commit.value.text().into_owned()))}
                        columns={[{ key: "name", header: "Name", editable: bob }, { key: "age", header: "Age", editable: true }]} />
                }
            },
            None,
        );
        let mut seen = Seen::default();
        // "5⏎6⏎7⏎" typed fast: the type-ahead string runs on from one cell to the next.
        seen.typed(&mut app, "5", "g-cell-1-age");
        seen.key(&mut app, "g-editor", "Enter");
        seen.typed(&mut app, "56", "g-cell-2-age");
        seen.key(&mut app, "g-editor", "Enter");
        seen.typed(&mut app, "567", "g-cell-3-age");
        // A key before the editor took the focus adds to the edit.
        seen.typed(&mut app, "5678", "g-cell-3-age");
        seen.key(&mut app, "g-editor", "Enter");
        // "b" goes to Bob's row, whose name edits: the "o" typed there starts its edit.
        seen.typed(&mut app, "b", "g-cell-1-name");
        seen.typed(&mut app, "bo", "g-cell-2-name");
        seen.key(&mut app, "g-editor", "Enter");
        let want = [(1.0, "age", "5"), (2.0, "age", "6"), (3.0, "age", "78"), (2.0, "name", "o")];
        assert_eq!(*commits.borrow(), want.map(|(key, column, value)| (key, column.to_string(), value.to_string())));
        assert_eq!(seen.focused[seen.focused.len() - 2..], ["g-editor", "g-cell-3-name"]);
    }

    #[test]
    fn the_row_being_edited_stays_mounted_as_it_scrolls_away_and_an_edit_whose_row_goes_ends_cancelled() {
        let rows = signal(many(80));
        let offset = signal(0.0);
        let commits: Log<(f64, String)> = Rc::default();
        let log = commits.clone();
        let mut app = Headless::new(
            move || {
                let log = log.clone();
                view! {
                    <DataGrid<Person> id="g" rows={rows} rowKey={|row: &Person, _| row.id} height={200} rowHeight={40}
                        offset={offset} onScroll={move |next, _, _| offset.set(next)}
                        onCommit={move |commit: super::DataGridCommit<Person>| log.borrow_mut().push((numbers(std::slice::from_ref(&commit.key))[0], commit.value.text().into_owned()))}
                        columns={[{ key: "name", header: "Name" }, { key: "age", header: "Age", editable: true, editValue: age_text }]} />
                }
            },
            None,
        );
        let mut seen = Seen::default();
        seen.key(&mut app, "g-cell-1-age", "F2");
        seen.change(&mut app, "g-editor", "209");
        seen.scroll(&mut app, "g-body", 1500.0, 3038.0);
        assert!(app.node("g-cell-2-name").is_none());
        assert!(app.node("g-editor").is_some());
        seen.scroll(&mut app, "g-body", 0.0, 3038.0);
        assert!(app.node("g-editor").is_some());
        // The same field all along: what native holds in it (the draft, the focus) stays.
        assert_eq!(seen.created.iter().filter(|id| *id == "g-editor").count(), 1);
        seen.key(&mut app, "g-editor", "Enter");
        assert_eq!(*commits.borrow(), [(1.0, "209".to_string())]);
        seen.key(&mut app, "g-cell-2-age", "F2");
        rows.update(|rows| rows.retain(|row| row.id != 2.0));
        app.advance(std::time::Duration::ZERO);
        seen.take(&mut app);
        assert!(app.node("g-editor").is_none());
        assert_eq!(seen.said.last().map(String::as_str), Some("Edit cancelled"));
        assert_eq!(commits.borrow().len(), 1);
    }

    #[test]
    fn an_open_edit_keeps_its_field_draft_and_focus_as_sizes_selection_and_columns_change() {
        #[derive(Clone, Copy, PartialEq)]
        struct Props {
            height: f64,
            row_height: f64,
            overscan: f64,
            selection: &'static str,
            columns: usize,
        }
        fn columns(set: usize) -> Vec<DataGridColumn<Person>> {
            let name = DataGridColumn::<Person>::new("name", "Name").editable(true);
            let age = DataGridColumn::<Person>::new("age", "Age").sortable(true);
            let id = DataGridColumn::<Person>::new("id", "Id");
            let wide = |column: DataGridColumn<Person>, width: f64| column.width(StyleValue::from(width));
            match set {
                0 => vec![name, age],
                // Its own width, another's, an order, a column added, one gone, its header.
                1 => vec![wide(name, 160.0), age],
                2 => vec![wide(name, 160.0), wide(age, 90.0)],
                3 => vec![wide(age, 90.0), wide(name, 160.0)],
                4 => vec![wide(age, 90.0), wide(name, 160.0), id],
                5 => vec![wide(name, 160.0), id],
                6 => vec![wide(name, 160.0).header("Full name"), id],
                // A frozen column: the grid scrolls sideways from now on.
                _ => vec![wide(name, 160.0), wide(id, 60.0).frozen("start")],
            }
        }
        let start = Props { height: 300.0, row_height: 40.0, overscan: 3.0, selection: "none", columns: 0 };
        let live = signal(start);
        let commits: Log<String> = Rc::default();
        let log = commits.clone();
        let mut app = Headless::new(
            move || {
                let get = move || live.get();
                let log = log.clone();
                view! {
                    <DataGrid<Person> id="g" rows={many(30)} rowKey={|row: &Person, _| row.id} columns={move || columns(get().columns)}
                        height={move || get().height} rowHeight={move || get().row_height} overscan={move || get().overscan}
                        selectionMode={move || get().selection.to_string()}
                        onCommit={move |commit: super::DataGridCommit<Person>| log.borrow_mut().push(commit.value.text().into_owned())} />
                }
            },
            None,
        );
        let mut seen = Seen::default();
        seen.take(&mut app);
        seen.key(&mut app, "g-cell-2-name", "F2");
        seen.change(&mut app, "g-editor", "draft");
        assert_eq!(seen.focused, ["g-editor"]);
        let steps = [
            Props { height: 260.0, ..start },
            Props { height: 260.0, row_height: 36.0, ..start },
            Props { height: 260.0, row_height: 36.0, overscan: 1.0, ..start },
            Props { height: 260.0, row_height: 36.0, overscan: 1.0, selection: "multiple", ..start },
            Props { height: 260.0, row_height: 36.0, overscan: 1.0, selection: "single", ..start },
        ];
        let mut last = start;
        for (step, props) in steps.into_iter().chain((1..=6).map(|columns| Props { columns, ..steps[4] })).enumerate() {
            let before = seen.created.len();
            live.set(props);
            app.advance(std::time::Duration::ZERO);
            seen.take(&mut app);
            // Nothing in place is built again: not the field, its cell, its row, the header.
            let created = &seen.created[before..];
            for id in ["g-editor", "g-cell-2-name", "g-row-2", "g-header", "g-head-name", "g-body"] {
                assert!(!created.iter().any(|made| made == id), "step {step}: {id} built again");
            }
            assert!(app.node("g-editor").is_some(), "step {step}");
            last = props;
        }
        assert_eq!(seen.focused, ["g-editor"], "the field kept the focus: nothing focused it again");
        // The sizes the grid shows are the new ones.
        let row = json(&mut app, "g-row-2");
        assert_eq!(row["style"]["height"], 36.0);
        assert_eq!(control(&mut app, "g-cell-2-name").selected, Some(false));
        assert_eq!(json(&mut app, "g-editor")["aria"]["label"], "Full name, row 2");
        // Columns that make the grid scroll sideways build it as one that does (as TSX does): the
        // field is built again with the draft, and takes the focus back.
        live.set(Props { columns: 7, ..last });
        app.advance(std::time::Duration::ZERO);
        seen.take(&mut app);
        assert_eq!(seen.focused, ["g-editor", "g-editor"]);
        seen.key(&mut app, "g-editor", "Enter");
        assert_eq!(*commits.borrow(), ["draft"]);
    }

    #[test]
    fn a_height_that_follows_the_window_resizes_the_rows_in_place() {
        let height = signal(300.0);
        let mut app = Headless::new(
            move || {
                view! {
                    <DataGrid<Person> id="g" rows={many(200)} rowKey={|row: &Person, _| row.id} height={height} rowHeight={40}
                        columns={[{ key: "name", header: "Name", sortable: true }, { key: "age", header: "Age" }]} />
                }
            },
            None,
        );
        let mut seen = Seen::default();
        seen.take(&mut app);
        let built = seen.created.len();
        for step in 1..=10 {
            height.set(300.0 - f64::from(step) * 10.0);
            app.advance(std::time::Duration::ZERO);
            seen.take(&mut app);
        }
        // Shrinking only takes rows away: nothing of the grid is built (the list's spacers are).
        assert!(seen.created[built..].iter().all(|id| !id.starts_with("g-")), "{:?}", &seen.created[built..]);
        let built = seen.created.len();
        height.set(340.0);
        app.advance(std::time::Duration::ZERO);
        seen.take(&mut app);
        // Growing builds the rows that come into view, and only those.
        assert!(seen.created[built..].iter().all(|id| id.starts_with("g-row-") || !id.starts_with("g-")), "{:?}", &seen.created[built..]);
        assert!(!seen.created[built..].iter().any(|id| id == "g-row-1" || id == "g-header" || id == "g-sort-name"));
        let now = shape(&mut app);
        // Ids are the thread's: the fresh grid takes them once this one's are gone.
        drop(app);
        let fresh = shape(&mut Headless::new(
            || {
                view! {
                    <DataGrid<Person> id="g" rows={many(200)} rowKey={|row: &Person, _| row.id} height={340} rowHeight={40}
                        columns={[{ key: "name", header: "Name", sortable: true }, { key: "age", header: "Age" }]} />
                }
            },
            None,
        ));
        assert!(now == fresh, "{:?}", difference(&now, &fresh, ""));
    }

    #[test]
    fn escape_on_an_edit_scrolled_out_of_view_scrolls_its_row_back_and_focuses_its_cell() {
        let offset = signal(0.0);
        let mut app = Headless::new(
            move || {
                view! {
                    <DataGrid<Person> id="g" rows={many(80)} rowKey={|row: &Person, _| row.id} height={200} rowHeight={40}
                        offset={offset} onScroll={move |next, _, _| offset.set(next)}
                        columns={[{ key: "name", header: "Name" }, { key: "age", header: "Age", editable: true }]} />
                }
            },
            None,
        );
        let mut seen = Seen::default();
        seen.key(&mut app, "g-cell-3-age", "F2");
        seen.scroll(&mut app, "g-body", 1500.0, 3038.0);
        seen.send(&mut app, Event::Escape(Escape { target: Some("g-editor".into()) }));
        // Row 3, the third, shows at the top of the 162 px under the header.
        assert_eq!(offset.get_untracked(), 80.0);
        assert_eq!(seen.focused, ["g-editor", "g-cell-3-age"]);
        assert!(app.node("g-cell-3-age").is_some());
    }

    #[test]
    fn the_edited_row_going_takes_focus_to_the_nearest_row_left_or_the_header() {
        let rows = signal(many(80));
        let offset = signal(0.0);
        let mut app = Headless::new(
            move || {
                view! {
                    <DataGrid<Person> id="g" rows={rows} rowKey={|row: &Person, _| row.id} height={200} rowHeight={40}
                        offset={offset} onScroll={move |next, _, _| offset.set(next)}
                        columns={[{ key: "name", header: "Name" }, { key: "age", header: "Age", editable: true }]} />
                }
            },
            None,
        );
        let mut seen = Seen::default();
        let remove = |app: &mut Headless, seen: &mut Seen, keep: &dyn Fn(f64) -> bool| {
            rows.update(|rows| rows.retain(|row| keep(row.id)));
            app.advance(std::time::Duration::ZERO);
            seen.take(app);
        };
        // In view: the next row takes its place.
        seen.key(&mut app, "g-cell-2-age", "F2");
        remove(&mut app, &mut seen, &|id| id != 2.0);
        assert_eq!(seen.focused.last().map(String::as_str), Some("g-cell-3-age"));
        // The two after it go too (a filter): the one before it is nearer.
        seen.key(&mut app, "g-cell-4-age", "F2");
        remove(&mut app, &mut seen, &|id| !(4.0..=6.0).contains(&id));
        assert_eq!(seen.focused.last().map(String::as_str), Some("g-cell-3-age"));
        // Scrolled out of view: the grid scrolls back to it, the third row.
        seen.key(&mut app, "g-cell-7-age", "F2");
        seen.scroll(&mut app, "g-body", 1500.0, 2878.0);
        remove(&mut app, &mut seen, &|id| id != 7.0);
        assert_eq!(seen.focused.last().map(String::as_str), Some("g-cell-8-age"));
        assert_eq!(offset.get_untracked(), 80.0);
        assert!(app.node("g-cell-8-age").is_some());
        // The last row: the one before it.
        seen.scroll(&mut app, "g-body", 2838.0, 2838.0);
        seen.key(&mut app, "g-cell-80-age", "F2");
        remove(&mut app, &mut seen, &|id| id != 80.0);
        assert_eq!(seen.focused.last().map(String::as_str), Some("g-cell-79-age"));
        seen.key(&mut app, "g-cell-79-age", "F2");
        remove(&mut app, &mut seen, &|_| false);
        assert_eq!(seen.focused.last().map(String::as_str), Some("g-head-age"));
        assert_eq!(seen.said.iter().filter(|text| *text == "Edit cancelled").count(), 5);
    }

    #[test]
    fn validates_empty_message_takes_the_value() {
        let commits: Log<String> = Rc::default();
        let log = commits.clone();
        let mut app = Headless::new(
            move || {
                let log = log.clone();
                view! {
                    <DataGrid<Person> id="g" rows={people()} rowKey={|row: &Person, _| row.id}
                        onCommit={move |commit: super::DataGridCommit<Person>| log.borrow_mut().push(commit.value.text().into_owned())}
                        columns={[{ key: "name", header: "Name", editable: true, validate: takes_all }]} />
                }
            },
            None,
        );
        let mut seen = Seen::default();
        seen.key(&mut app, "g-cell-1-name", "F2");
        seen.change(&mut app, "g-editor", "Annie");
        seen.key(&mut app, "g-editor", "Enter");
        assert_eq!(*commits.borrow(), ["Annie"]);
        assert_eq!(seen.focused.last().map(String::as_str), Some("g-cell-2-name"));
    }

    #[test]
    fn a_refused_value_shows_its_message_and_refused_as_focus_leaves_the_edit_ends_cancelled() {
        let commits: Log<String> = Rc::default();
        let log = commits.clone();
        let mut app = Headless::new(
            move || {
                let log = log.clone();
                view! {
                    <DataGrid<Person> id="g" rows={people()} rowKey={|row: &Person, _| row.id}
                        onCommit={move |commit: super::DataGridCommit<Person>| log.borrow_mut().push(commit.value.text().into_owned())}
                        columns={[{ key: "name", header: "Name" }, { key: "age", header: "Age", editable: true, validate: age_check }]} />
                }
            },
            None,
        );
        let shown = |app: &mut Headless| app.document().to_string().contains("\"Age must be a whole number\"");
        let mut seen = Seen::default();
        seen.key(&mut app, "g-cell-1-age", "F2");
        seen.change(&mut app, "g-editor", "x");
        assert!(!shown(&mut app));
        seen.key(&mut app, "g-editor", "Enter");
        assert!(shown(&mut app));
        assert!(app.node("g-editor").is_some());
        seen.send(&mut app, Event::Blur(Target::new("g-editor")));
        assert!(app.node("g-editor").is_none());
        assert!(!shown(&mut app));
        assert_eq!(seen.said, ["Age must be a whole number", "Age must be a whole number. Edit cancelled"]);
        assert!(commits.borrow().is_empty());
    }

    /// Where two documents first differ, and how.
    fn difference(a: &Value, b: &Value, at: &str) -> Option<String> {
        match (a, b) {
            (Value::Object(a), Value::Object(b)) => a.keys().chain(b.keys()).find_map(|key| {
                let (x, y) = (a.get(key).unwrap_or(&Value::Null), b.get(key).unwrap_or(&Value::Null));
                difference(x, y, &format!("{at}.{key}"))
            }),
            (Value::Array(a), Value::Array(b)) if a.len() == b.len() => a.iter().zip(b).enumerate().find_map(|(index, (x, y))| difference(x, y, &format!("{at}[{index}]"))),
            _ if a == b => None,
            _ => {
                let short = |value: &Value| value.to_string().chars().take(300).collect::<String>();
                Some(format!("{at}: {} != {}", short(a), short(b)))
            }
        }
    }

    #[derive(Clone, Copy, PartialEq)]
    struct Given {
        rows: usize,
        editable: bool,
        height: f64,
        row_height: f64,
        offset: f64,
        overscan: f64,
        sort: Option<&'static str>,
        sort_mode: &'static str,
        filter: &'static str,
        filter_mode: &'static str,
        selection: &'static str,
        selected: &'static [f64],
        rtl: bool,
    }

    fn given_columns(editable: bool) -> Vec<DataGridColumn<Person>> {
        vec![DataGridColumn::new("name", "Name").sortable(true).editable(editable), DataGridColumn::new("age", "Age").sortable(true)]
    }

    #[test]
    fn every_prop_given_a_signal_follows_it_as_a_fresh_render_shows() {
        let a = Given {
            rows: 30,
            editable: false,
            height: 300.0,
            row_height: 40.0,
            offset: 0.0,
            overscan: 3.0,
            sort: None,
            sort_mode: "local",
            filter: "",
            filter_mode: "local",
            selection: "none",
            selected: &[],
            rtl: false,
        };
        let changes = [
            Given { rows: 12, ..a },
            Given { editable: true, ..a },
            Given { height: 200.0, ..a },
            Given { row_height: 30.0, ..a },
            Given { offset: 120.0, ..a },
            Given { overscan: 0.0, ..a },
            Given { sort: Some("desc"), ..a },
            Given { sort: Some("desc"), sort_mode: "manual", ..a },
            Given { filter: "P1", ..a },
            Given { filter: "P1", filter_mode: "manual", ..a },
            Given { selection: "multiple", selected: &[2.0, 3.0], ..a },
            Given { selection: "single", selected: &[4.0], editable: true, ..a },
            Given { rows: 0, ..a },
            Given { rows: 0, editable: true, ..a },
            Given { rtl: true, ..a },
            Given { rtl: true, editable: true, ..a },
        ];
        for b in changes {
            let fixed = move || {
                view! {
                    <DataGrid<Person> id="g" rows={many(b.rows)} rowKey={|row: &Person, _| row.id} columns={given_columns(b.editable)} height={b.height}
                        rowHeight={b.row_height} offset={b.offset} overscan={b.overscan} sort={b.sort.map(|direction| DataGridSort::new("name", direction))}
                        sortMode={b.sort_mode} filter={b.filter} filterMode={b.filter_mode} selectionMode={b.selection} selectedKeys={b.selected.to_vec()}
                        style={direction(b.rtl)} />
                }
            };
            let live = signal(a);
            let rows = computed(move || many(live.get().rows));
            let mut app = Headless::new(
                move || {
                    let get = move || live.get();
                    view! {
                        <DataGrid<Person> id="g" rows={rows} rowKey={|row: &Person, _| row.id} columns={move || given_columns(get().editable)}
                            height={move || get().height} rowHeight={move || get().row_height} offset={move || get().offset} overscan={move || get().overscan}
                            sort={move || get().sort.map(|direction| DataGridSort::new("name", direction))} sortMode={move || get().sort_mode.to_string()}
                            filter={move || get().filter.to_string()} filterMode={move || get().filter_mode.to_string()}
                            selectionMode={move || get().selection.to_string()} selectedKeys={move || get().selected.to_vec()} style={move || direction(get().rtl)} />
                    }
                },
                None,
            );
            live.set(b);
            app.advance(std::time::Duration::ZERO);
            let after = shape(&mut app);
            drop(app);
            let fresh = shape(&mut Headless::new(fixed, None));
            assert!(after == fresh, "{:?}: {:?}", (b.rows, b.editable, b.height, b.row_height, b.offset, b.overscan, b.sort, b.selection, b.rtl), difference(&after, &fresh, ""));
        }
    }

    /// The generated sweep's form (no `id`, so the parts are named after `use_id`'s), with rows showing.
    #[test]
    fn without_an_id_props_follow_their_signals_while_rows_show() {
        #[derive(Clone, Copy, PartialEq, Debug)]
        struct Given {
            header: &'static str,
            height: f64,
            row_height: f64,
            overscan: f64,
            selection: &'static str,
            selected: &'static [f64],
            sort: Option<&'static str>,
            padding: f64,
        }
        fn columns(header: &str) -> Vec<DataGridColumn<Person>> {
            vec![DataGridColumn::new("name", header).sortable(true).editable(true), DataGridColumn::new("age", "Age").sortable(true)]
        }
        fn padded(padding: f64) -> Style {
            Style::new().with(StyleKey::Padding, padding)
        }
        let a = Given { header: "Name", height: 200.0, row_height: 40.0, overscan: 2.0, selection: "none", selected: &[], sort: None, padding: 0.0 };
        let changes = [
            Given { header: "Name-b", ..a },
            Given { height: 120.0, ..a },
            Given { row_height: 30.0, ..a },
            Given { overscan: 0.0, ..a },
            Given { selection: "multiple", selected: &[2.0, 3.0], ..a },
            Given { selection: "single", selected: &[1.0], ..a },
            Given { sort: Some("desc"), ..a },
            Given { padding: 4.0, ..a },
        ];
        for b in changes {
            let fixed = move || {
                view! {
                    <DataGrid<Person> rows={many(8)} rowKey={|row: &Person, _| row.id} columns={columns(b.header)} height={b.height} rowHeight={b.row_height}
                        overscan={b.overscan} selectionMode={b.selection} selectedKeys={b.selected.to_vec()} sort={b.sort.map(|direction| DataGridSort::new("name", direction))}
                        style={padded(b.padding)} />
                }
            };
            let live = signal(a);
            let mut app = Headless::new(
                move || {
                    let get = move || live.get();
                    view! {
                        <DataGrid<Person> rows={many(8)} rowKey={|row: &Person, _| row.id} columns={move || columns(get().header)} height={move || get().height}
                            rowHeight={move || get().row_height} overscan={move || get().overscan} selectionMode={move || get().selection.to_string()}
                            selectedKeys={move || get().selected.to_vec()} sort={move || get().sort.map(|direction| DataGridSort::new("name", direction))}
                            style={move || padded(get().padding)} />
                    }
                },
                None,
            );
            live.set(b);
            app.advance(std::time::Duration::ZERO);
            let after = shape(&mut app);
            drop(app);
            let fresh = shape(&mut Headless::new(fixed, None));
            assert!(after == fresh, "{b:?}: {:?}", difference(&after, &fresh, ""));
        }
    }

    /// Its classes are over its look and its `height` and under its style, a class string as a
    /// literal `view!` folds into `style` (TSX's `jsx` folds both), unknown classes left out.
    #[test]
    fn its_classes_are_over_its_look_and_height() {
        let mut app = Headless::new(
            || view! { <DataGrid<Person> id="g" height={200} className={String::from("p-2 sweep-unknown bg-zinc-100 h-10")} style={{ padding: 3 }} rows={Vec::<Person>::new()} rowKey={|row: &Person, _| row.id} columns={given_columns(true)} /> },
            None,
        );
        let style = app.node("g").unwrap().style.to_json();
        assert_eq!(style.get("background"), Some(&serde_json::json!("#f4f4f5")));
        assert_eq!(style.get("height"), Some(&serde_json::json!(40)));
        assert_eq!(style.get("padding"), Some(&serde_json::json!(3)));
        assert_eq!(style.get("borderWidth"), Some(&serde_json::json!(1)));
    }

    #[test]
    fn props_left_out_take_their_defaults_as_props_not_given_do() {
        let fixed = || view! { <DataGrid<Person> id="g" rows={Vec::<Person>::new()} rowKey={|row: &Person, _| row.id} columns={given_columns(true)} /> };
        let left_out = || {
            let size = || Prop::<f64>::maybe(|| None);
            let text = || Prop::<String>::maybe(|| None);
            view! {
                <DataGrid<Person> id="g" rows={Vec::<Person>::new()} rowKey={|row: &Person, _| row.id} columns={given_columns(true)} height={size()} rowHeight={size()}
                    overscan={size()} offset={size()} selectionMode={text()} sortMode={text()} filter={text()} filterMode={text()} empty={size()} />
            }
        };
        let after = shape(&mut Headless::new(left_out, None));
        let fresh = shape(&mut Headless::new(fixed, None));
        assert!(after == fresh, "{:?}", difference(&after, &fresh, ""));
    }

    #[test]
    fn its_parts_follow_a_reactive_id() {
        let fixed = || {
            view! {
                <DataGrid<Person> id="h" rows={many(4)} rowKey={|row: &Person, _| row.id} columns={given_columns(true)} sort={DataGridSort::new("name", "asc")} />
            }
        };
        let id = signal("g".to_string());
        let mut app = Headless::new(
            move || view! { <DataGrid<Person> id={id} rows={many(4)} rowKey={|row: &Person, _| row.id} columns={given_columns(true)} sort={DataGridSort::new("name", "asc")} /> },
            None,
        );
        id.set("h".into());
        app.advance(std::time::Duration::ZERO);
        let after = shape(&mut app);
        // Typing finds its cell by the id it has now.
        Seen::default().typed(&mut app, "x", "h-cell-2-name");
        assert!(app.node("h-editor").is_some(), "the cell named after the new id edits");
        drop(app);
        let fresh = shape(&mut Headless::new(fixed, None));
        assert!(after == fresh, "{:?}", difference(&after, &fresh, ""));
    }

    #[test]
    fn an_empty_closure_shows_text_numbers_and_views_as_fixed_ones() {
        let mount = |build: Box<dyn Fn() -> Node>| {
            let mut app = Headless::new(build, None);
            let document = shape(&mut app);
            drop(app);
            document
        };
        type Build = Box<dyn Fn() -> Node>;
        let pairs: [(Build, Build); 4] = [
            (
                Box::new(|| view! { <DataGrid<Person> id="g" rows={Vec::<Person>::new()} rowKey={|row: &Person, _| row.id} columns={given_columns(false)} empty={move || "none".to_string()} /> }),
                Box::new(|| view! { <DataGrid<Person> id="g" rows={Vec::<Person>::new()} rowKey={|row: &Person, _| row.id} columns={given_columns(false)} empty="none" /> }),
            ),
            (
                Box::new(|| view! { <DataGrid<Person> id="g" rows={Vec::<Person>::new()} rowKey={|row: &Person, _| row.id} columns={given_columns(false)} empty={move || 3.5} /> }),
                Box::new(|| view! { <DataGrid<Person> id="g" rows={Vec::<Person>::new()} rowKey={|row: &Person, _| row.id} columns={given_columns(false)} empty={3.5} /> }),
            ),
            (
                Box::new(|| view! { <DataGrid<Person> id="g" rows={Vec::<Person>::new()} rowKey={|row: &Person, _| row.id} columns={given_columns(false)} empty={move || 3} /> }),
                Box::new(|| view! { <DataGrid<Person> id="g" rows={Vec::<Person>::new()} rowKey={|row: &Person, _| row.id} columns={given_columns(false)} empty={3} /> }),
            ),
            (
                Box::new(|| view! { <DataGrid<Person> id="g" rows={Vec::<Person>::new()} rowKey={|row: &Person, _| row.id} columns={given_columns(false)} empty={move || view! { <Text>"none"</Text> }} /> }),
                Box::new(|| view! { <DataGrid<Person> id="g" rows={Vec::<Person>::new()} rowKey={|row: &Person, _| row.id} columns={given_columns(false)} empty={<Text>"none"</Text>} /> }),
            ),
        ];
        for (index, (followed, fixed)) in pairs.into_iter().enumerate() {
            let (followed, fixed) = (mount(followed), mount(fixed));
            assert!(followed == fixed, "{index}: {:?}", difference(&followed, &fixed, ""));
        }
    }

    #[test]
    fn an_empty_signal_shows_its_text_as_it_changes() {
        let text = signal("none".to_string());
        let mut app = Headless::new(move || view! { <DataGrid<Person> id="g" rows={Vec::<Person>::new()} rowKey={|row: &Person, _| row.id} columns={given_columns(false)} empty={text} /> }, None);
        text.set("nothing here".into());
        app.advance(std::time::Duration::ZERO);
        let after = shape(&mut app);
        drop(app);
        let fixed = shape(&mut Headless::new(|| view! { <DataGrid<Person> id="g" rows={Vec::<Person>::new()} rowKey={|row: &Person, _| row.id} columns={given_columns(false)} empty="nothing here" /> }, None));
        assert_eq!(after, fixed);
    }

    fn nodes(node: &Value) -> usize {
        1 + node["children"].as_array().map_or(0, |children| children.iter().map(nodes).sum())
    }

    /// The process's private bytes (Windows' `PagefileUsage`), for the benchmark.
    #[cfg(windows)]
    fn private_bytes() -> f64 {
        #[repr(C)]
        struct Counters {
            cb: u32,
            _page_faults: u32,
            /// Peak and current working set, quota pools, pagefile usage and its peak.
            sizes: [usize; 8],
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentProcess() -> *mut std::ffi::c_void;
            fn K32GetProcessMemoryInfo(process: *mut std::ffi::c_void, counters: *mut Counters, size: u32) -> i32;
        }
        let mut counters = Counters { cb: size_of::<Counters>() as u32, _page_faults: 0, sizes: [0; 8] };
        // SAFETY: `counters` is a PROCESS_MEMORY_COUNTERS of the size it says; the process's pseudo
        // handle needs no closing.
        let read = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
        assert_ne!(read, 0, "K32GetProcessMemoryInfo failed");
        counters.sizes[6] as f64
    }

    #[cfg(not(windows))]
    fn private_bytes() -> f64 {
        f64::NAN
    }

    /// 100,000 rows: what building, scrolling, selecting, sorting, filtering and a window resizing
    /// the grid cost, in time and in private bytes beyond the rows', and the nodes mounted; with the
    /// columns' keys read by name (`Record::field`) or given as fields (read directly). One process
    /// each, so neither reuses the other's freed memory:
    /// `cargo test -p tarve --features testing --lib --release data_grid::tests::a_hundred_thousand_rows_by_name -- --ignored --nocapture`
    /// (and `…_by_field`).
    #[test]
    #[ignore = "a benchmark: run it with --ignored --nocapture"]
    fn a_hundred_thousand_rows_by_name() {
        a_hundred_thousand_rows(true);
    }

    #[test]
    #[ignore = "a benchmark: run it with --ignored --nocapture"]
    fn a_hundred_thousand_rows_by_field() {
        a_hundred_thousand_rows(false);
    }

    fn a_hundred_thousand_rows(by_name: bool) {
        use crate::__private::{Field, key};
        use std::time::{Duration, Instant};
        const COUNT: usize = 100_000;
        let mb = |bytes: f64| bytes / 1_048_576.0;
        // A control as busy as the machine is: the same work as one sort, with no grid around it.
        let control = || {
            let names: Vec<String> = (0..COUNT).map(|index| format!("P{}", (index * 7_919) % COUNT)).collect();
            let started = Instant::now();
            let mut order: Vec<usize> = (0..COUNT).collect();
            order.sort_by(|&a, &b| super::collate(&crate::typeahead::fold_name(&names[a]), &crate::typeahead::fold_name(&names[b])));
            std::hint::black_box(order);
            started.elapsed()
        };
        let control_before = control();
        {
            let columns = move || {
                let column = DataGridColumn::<Person>::new;
                if by_name {
                    vec![column("name", "Name").sortable(true), column("age", "Age").sortable(true), column("id", "Id")]
                } else {
                    vec![
                        column("", "Name").key(Field::<{ key("name") }>("name")).sortable(true),
                        column("", "Age").key(Field::<{ key("age") }>("age")).sortable(true),
                        column("", "Id").key(Field::<{ key("id") }>("id")),
                    ]
                }
            };
            let before_rows = private_bytes();
            let rows = signal(many(COUNT));
            let offset = signal(0.0);
            let height = signal(600.0);
            let sort = signal(None::<DataGridSort>);
            let filter = signal(String::new());
            let selected = signal(Vec::<f64>::new());
            let base = private_bytes();
            let started = Instant::now();
            let mut app = Headless::new(
                move || {
                    view! {
                        <DataGrid<Person> id="g" rows={rows} rowKey={|row: &Person, _| row.id} height={height} rowHeight={30}
                            offset={offset} onScroll={move |next, _, _| offset.set(next)} sort={sort} onSortChange={move |next| sort.set(next)} filter={filter}
                            selectionMode="multiple" selectedKeys={selected} onSelectionChange={move |keys| selected.set(numbers(&keys))}
                            columns={columns()} />
                    }
                },
                None,
            );
            let build = started.elapsed();
            let built_bytes = private_bytes() - base;
            let mounted = nodes(&app.document()["root"]);
            let mut seen = Seen::default();
            let max = COUNT as f64 * 30.0 - 562.0;
            let time = |app: &mut Headless, seen: &mut Seen, times: u32, step: &dyn Fn(&mut Headless, &mut Seen, u32)| {
                let started = Instant::now();
                for at in 0..times {
                    step(app, seen, at);
                }
                started.elapsed() / times
            };
            let scroll = time(&mut app, &mut seen, 200, &|app, seen, at| seen.scroll(app, "g-body", f64::from(at) * 14_999.0 % max, max));
            let scrolled = nodes(&app.document()["root"]);
            let scrolled_bytes = private_bytes() - base;
            seen.scroll(&mut app, "g-body", 0.0, max);
            let click = time(&mut app, &mut seen, 50, &|app, seen, at| seen.click(app, &format!("g-row-{}", at % 10 + 1), None));
            seen.click(&mut app, "g-row-1", None);
            seen.scroll(&mut app, "g-body", 1_500_000.0, max);
            let started = Instant::now();
            seen.click(&mut app, "g-row-50001", modified(Keys { shift: true, ..Keys::default() }));
            let range = started.elapsed();
            let range_len = selected.with(Vec::len);
            let started = Instant::now();
            seen.key(&mut app, "g-row-50001", "SelectAll");
            let all = started.elapsed();
            let all_len = selected.with(Vec::len);
            let selected_bytes = private_bytes() - base;
            let started = Instant::now();
            seen.click(&mut app, "g-sort-name", None);
            let sort_name = started.elapsed();
            let started = Instant::now();
            seen.click(&mut app, "g-sort-name", None);
            let sort_flip = started.elapsed();
            let started = Instant::now();
            seen.click(&mut app, "g-sort-age", None);
            let sort_age = started.elapsed();
            let sorted_bytes = private_bytes() - base;
            seen.scroll(&mut app, "g-body", 0.0, max);
            let started = Instant::now();
            filter.set("P12345".into());
            app.advance(Duration::ZERO);
            let filtered = started.elapsed();
            let filtered_len = row_keys(&mut app, "g").len();
            let started = Instant::now();
            filter.set(String::new());
            app.advance(Duration::ZERO);
            let unfiltered = started.elapsed();
            let started = Instant::now();
            rows.update(|rows| rows[COUNT / 2].name = "changed".into());
            app.advance(Duration::ZERO);
            let edit_one = started.elapsed();
            let sorted = nodes(&app.document()["root"]);
            // A window drag: 600 px down to 400 and back, a step a frame.
            let resize = time(&mut app, &mut seen, 100, &|app, seen, at| {
                height.set(600.0 - f64::from(if at < 50 { at } else { 100 - at }) * 4.0);
                app.advance(Duration::ZERO);
                seen.take(app);
            });
            let resized_bytes = private_bytes() - base;
            drop(app);
            let keys = if by_name { "keys read by name (Record::field)" } else { "keys given as fields (read directly)" };
            let control_after = control();
            eprintln!("DataGrid, {COUNT} rows, 3 columns, 600 px at 30 px a row, {keys}:");
            eprintln!("  control (a sort of {COUNT} names, no grid): {control_before:?} before, {control_after:?} after");
            eprintln!("  build {build:?} ({mounted} nodes mounted)");
            eprintln!("  scroll {scroll:?} a jump ({scrolled} nodes mounted after)");
            eprintln!("  click-select {click:?}; shift-click range of {range_len} {range:?}; select all {all_len} {all:?}");
            eprintln!("  sort by name {sort_name:?}; flip direction {sort_flip:?}; sort by age {sort_age:?} ({sorted} nodes mounted after)");
            eprintln!("  filter to {filtered_len} rows {filtered:?}; filter cleared {unfiltered:?}");
            eprintln!("  one row changed (sorted by age) {edit_one:?}");
            eprintln!("  height resized {resize:?} a step");
            eprintln!(
                "  memory: the rows {:.1} MB; the grid beyond them {:.1} MB built, {:.1} MB after scrolling, {:.1} MB after selecting all, {:.1} MB after sorting, {:.1} MB at the end",
                mb(base - before_rows),
                mb(built_bytes),
                mb(scrolled_bytes),
                mb(selected_bytes),
                mb(sorted_bytes),
                mb(resized_bytes)
            );
            assert_eq!(range_len, 50_001);
            assert_eq!(all_len, COUNT);
            assert_eq!(filtered_len, 1);
            assert!(mounted < 400 && scrolled < 400 && sorted < 400, "only the rows in view mount: {mounted}, {scrolled}, {sorted}");
        }
    }
}
