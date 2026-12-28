//! `<Table columns data rowKey empty onRowClick>` (packages/core/src/extra-controls.ts): a header
//! row naming the columns, then a row per item of `data` (a button while `onRowClick` is set), or
//! `empty` while there is none.
//!
//! Rows are the app's type, `R: Record`, as a DataGrid's: a column's cell is what its `render`
//! builds of the row, else its `accessor`'s, the name of a field of the row (`Record::field`, which
//! `tarve::record!` writes) or a function building the cell. The rows follow `data` and the
//! columns `columns` (a signal or a closure): a change of the columns builds the rows again; a
//! change of `data` keeps each row by its key (`rowKey`, else its index) with its element and its
//! cells', building a row's cells' content again only when its data changed, or its index while a
//! column's cell is a closure's (`render`, a closure `accessor`: it may read the index), so the rows
//! compare (`PartialEq`); its border and label follow.
//! `<DataTable>` is the same table under another name.
//! Differs from TSX: `rowKey` takes the row by reference (`&T`), where TSX passes the row object.
use super::collection_selection::{Collection, Read};
use super::data_grid::{CellValue, ColumnHeader, IntoColumnKey, IntoHeader, Record};
use super::sheet::{app_id, part, with_id};
use super::virtual_list::{Built, Content, ListEq, ListItem, ListKey, build_first, content_owned};
use super::{For, Pressable, Row, Show, Text, View};
use crate::dom::attr::AttrValue;
use crate::dom::kind::Kind;
use crate::dom::{self, D_PROPS, Node};
use crate::elements::{CONTROL, ControlProps, ElementProps, Tag};
use crate::props::markers::{Plain, Reactive};
use crate::props::{IntoProp, Prop, create, create_at};
use crate::reactive::{Owner, untrack};
use crate::style::{Style, StyleKey, StyleValue, tokens};
use crate::surface::{PropInfo, TagInfo};
use crate::view::{View as Viewable, dynamic, follow};
use std::cell::RefCell;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides};

/// What `empty` shows (TSX `Child`): text and numbers in the table's type, `true`/`false` and
/// nothing as plain text, an element as it is; markup built again each time the table runs out of
/// rows, as TSX mounts the same element again; a closure giving one, shown again as what it reads
/// changes.
#[derive(Default)]
pub enum TableCell {
    /// `null` or `undefined`: an empty text.
    #[default]
    Nothing,
    Bool(bool),
    /// A string or a number.
    Text(String),
    Element(Node),
    Markup(Rc<dyn Fn() -> Node>),
    Dynamic(Rc<dyn Fn() -> TableCell>),
}

impl<F: Fn() -> C + 'static, C: Into<TableCell>> From<F> for TableCell {
    fn from(read: F) -> Self {
        Self::Dynamic(Rc::new(move || read().into()))
    }
}

impl From<&str> for TableCell {
    fn from(text: &str) -> Self {
        Self::Text(text.to_string())
    }
}

impl From<String> for TableCell {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<&String> for TableCell {
    fn from(text: &String) -> Self {
        Self::Text(text.clone())
    }
}

macro_rules! numbers {
    ($($type:ty),*) => {$(
        impl From<$type> for TableCell {
            fn from(number: $type) -> Self {
                Self::Text(crate::props::number(number as f64).to_string())
            }
        }
    )*};
}
numbers!(i32, i64, u32, u64, usize, f32);

impl From<f64> for TableCell {
    fn from(number: f64) -> Self {
        Self::Text(crate::props::number(number).to_string())
    }
}

impl From<bool> for TableCell {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<Node> for TableCell {
    fn from(node: Node) -> Self {
        Self::Element(node)
    }
}

impl<T: Into<TableCell>> From<Option<T>> for TableCell {
    fn from(value: Option<T>) -> Self {
        value.map_or(Self::Nothing, Into::into)
    }
}

/// What `empty` takes: text, a number or `true`/`false` (fixed, or a signal or closure giving one),
/// an element, a closure building one, or an `Option` of one of these.
pub trait IntoTableEmpty<M> {
    fn into_table_empty(self) -> TableCell;
}

/// What tells `IntoTableEmpty`'s impls apart.
#[doc(hidden)]
pub mod empty_kinds {
    pub struct Words;
    pub struct Number;
    pub struct Truth;
    pub struct Built;
    pub struct Builds;
    pub struct Optional;
}

/// What a table without rows shows while `empty` is left out.
const NO_RESULTS: &str = "No results.";

/// A prop's value as a cell: fixed, or followed (`NO_RESULTS` while a `Prop::maybe` is left out).
fn cell_of<T: Into<TableCell> + 'static>(prop: Prop<T>) -> TableCell {
    match prop {
        Prop::Static(value) => value.into(),
        Prop::Dynamic(read) => TableCell::Dynamic(Rc::new(move || crate::props::present(&*read).map_or_else(|| TableCell::from(NO_RESULTS), Into::into))),
    }
}

/// Left out (`None`), as when not given: the default.
fn given_cell<T: Into<TableCell> + 'static>(given: impl IntoProp<Prop<T>>) -> TableCell {
    if IntoProp::is_left_out(&given) {
        return TableCell::from(NO_RESULTS);
    }
    cell_of(given.into_prop())
}

impl<T: IntoProp<Prop<String>>> IntoTableEmpty<empty_kinds::Words> for T {
    fn into_table_empty(self) -> TableCell {
        given_cell(self)
    }
}

impl<T: IntoProp<Prop<f64>>> IntoTableEmpty<empty_kinds::Number> for T {
    fn into_table_empty(self) -> TableCell {
        given_cell(self)
    }
}

impl<T: IntoProp<Prop<bool>>> IntoTableEmpty<empty_kinds::Truth> for T {
    fn into_table_empty(self) -> TableCell {
        given_cell(self)
    }
}

impl IntoTableEmpty<empty_kinds::Built> for Node {
    fn into_table_empty(self) -> TableCell {
        TableCell::Element(self)
    }
}

/// Markup, built again each time the table shows it.
impl<F: Fn() -> Node + 'static> IntoTableEmpty<crate::props::markers::Written> for crate::view::Markup<F> {
    fn into_table_empty(self) -> TableCell {
        TableCell::Markup(Rc::new(self.0))
    }
}

// Only closures giving an element: one giving text, a number or a bool is one of those.
impl<F: Fn() -> Node + 'static> IntoTableEmpty<empty_kinds::Builds> for F {
    fn into_table_empty(self) -> TableCell {
        TableCell::Dynamic(Rc::new(move || TableCell::Element(self())))
    }
}

// Text, a number or a bool in an `Option` is one of those (`given_cell`); `None`, the default.
impl IntoTableEmpty<empty_kinds::Optional> for Option<Node> {
    fn into_table_empty(self) -> TableCell {
        self.map_or_else(|| TableCell::from(NO_RESULTS), TableCell::Element)
    }
}

/// A field's value as a cell shows it (extra-controls.ts `tableValue`): none is an empty text.
impl From<CellValue<'_>> for TableCell {
    fn from(value: CellValue<'_>) -> Self {
        match value {
            CellValue::Bool(value) => Self::Bool(value),
            value => Self::Text(value.text().into_owned()),
        }
    }
}

impl TableCell {
    /// A body cell (extra-controls.ts `asCell`).
    fn into_cell(self) -> Node {
        match self {
            Self::Nothing => create_at(Text, |p| p.children(|| ""), 0),
            Self::Bool(value) => create_at(Text, move |p| p.children(move || value.to_string()), 0),
            Self::Text(text) => create_at(Text, move |p| p.size(13).children(move || text), 0),
            Self::Element(node) => node,
            Self::Markup(build) => build(),
            Self::Dynamic(read) => dynamic(move || read().into_cell()),
        }
    }

    /// What `held` shows again: the same text or markup, or the element the first time.
    fn again(held: &RefCell<TableCell>) -> Self {
        match &mut *held.borrow_mut() {
            Self::Nothing => Self::Nothing,
            Self::Bool(value) => Self::Bool(*value),
            Self::Text(text) => Self::Text(text.clone()),
            Self::Markup(build) => Self::Markup(build.clone()),
            Self::Dynamic(read) => Self::Dynamic(read.clone()),
            element => std::mem::take(element),
        }
    }
}

/// A column header: text in the muted header type, a view as it builds.
fn header_node(header: &ColumnHeader) -> Node {
    match header {
        ColumnHeader::Text(text) => {
            let text = text.clone();
            create(Text, move |p| p.size(12).weight(600).color("var(--muted-foreground)").children(move || text))
        }
        ColumnHeader::View(build) => build(),
    }
}

type CellFn<R> = Rc<dyn Fn(&R, usize) -> Node>;
type FieldFn<R> = for<'a> fn(&'a R) -> CellValue<'a>;

/// A column's `accessor`: a field of the row (TSX `keyof T`), read directly where it was given as
/// one of the row type and by name (`Record::field`) otherwise, or a function of the row and its
/// index building its cell.
pub enum Accessor<R: 'static> {
    Field(String, Option<FieldFn<R>>),
    Build(CellFn<R>),
}

impl<R> Clone for Accessor<R> {
    fn clone(&self) -> Self {
        match self {
            Self::Field(name, read) => Self::Field(name.clone(), *read),
            Self::Build(build) => Self::Build(build.clone()),
        }
    }
}

impl<R: Record> Accessor<R> {
    /// The cell of `row` (extra-controls.ts `tableValue` and `asCell`).
    fn cell(&self, row: &R, index: usize) -> Node {
        match self {
            Self::Field(name, read) => TableCell::from(read.map_or_else(|| row.field(name), |read| read(row))).into_cell(),
            Self::Build(build) => build(row, index),
        }
    }
}

/// What `accessor` takes: a field as DataGrid's column `key` takes one (`IntoColumnKey`), or a
/// closure of the row and its index building a view. In markup a string literal is a field of the
/// row type, read directly, so a name the row has no field of is a compile error, as TSX's
/// `keyof T`; any other string is a name read by `Record::field`.
///
/// ```
/// use tarve::prelude::*;
/// tarve::record! { pub struct Person { pub name: String } }
/// fn table(data: Vec<Person>) -> Node {
///     view! { <Table<Person> data={data} columns={[{ key: "name", header: "Name", accessor: "name" }]} /> }
/// }
/// ```
///
/// ```compile_fail,E0277
/// use tarve::prelude::*;
/// tarve::record! { pub struct Person { pub name: String } }
/// fn table(data: Vec<Person>) -> Node {
///     view! { <Table<Person> data={data} columns={[{ key: "name", header: "Name", accessor: "nmae" }]} /> }
/// }
/// ```
pub trait IntoAccessor<R, M> {
    fn into_accessor(self) -> Accessor<R>;
}

impl<R, K: IntoColumnKey<R>> IntoAccessor<R, Plain> for K {
    fn into_accessor(self) -> Accessor<R> {
        let (name, read) = self.into_key();
        Accessor::Field(name, read)
    }
}

impl<R, F: Fn(&R, usize) -> V + 'static, V: Viewable> IntoAccessor<R, Reactive> for F {
    fn into_accessor(self) -> Accessor<R> {
        Accessor::Build(Rc::new(move |row, index| self(row, index).into_node()))
    }
}

/// One column (`{ key: "name", header: "Name", accessor: "name", width: 120, align: "end" }`).
pub struct TableColumn<R: 'static> {
    pub key: String,
    pub header: ColumnHeader,
    pub accessor: Option<Accessor<R>>,
    /// What a cell shows in place of its accessor's.
    pub render: Option<CellFn<R>>,
    /// A number (px) or any CSS length; without, the column takes a share of what is left.
    pub width: Option<StyleValue>,
    pub align: Option<String>,
}

impl<R> Default for TableColumn<R> {
    fn default() -> Self {
        Self { key: String::new(), header: ColumnHeader::default(), accessor: None, render: None, width: None, align: None }
    }
}

impl<R> Clone for TableColumn<R> {
    fn clone(&self) -> Self {
        Self {
            key: self.key.clone(),
            header: self.header.clone(),
            accessor: self.accessor.clone(),
            render: self.render.clone(),
            width: self.width.clone(),
            align: self.align.clone(),
        }
    }
}

/// The members an object literal sets.
#[allow(non_snake_case)]
impl<R: 'static> TableColumn<R> {
    pub fn new(key: impl Into<String>, header: impl Into<String>) -> Self {
        Self { key: key.into(), header: ColumnHeader::Text(header.into()), ..Self::default() }
    }

    pub fn key(mut self, key: impl IntoProp<String>) -> Self {
        self.key = key.into_prop();
        self
    }

    pub fn header<M>(mut self, header: impl IntoHeader<M>) -> Self {
        self.header = header.into_header();
        self
    }

    pub fn accessor<M>(mut self, accessor: impl IntoAccessor<R, M>) -> Self {
        self.accessor = Some(accessor.into_accessor());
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

    /// `{ ...base }`: every member from `base`.
    pub fn spread(self, base: Self) -> Self {
        base
    }
}

impl<R> crate::object::FromOptions for TableColumn<R> {
    type Options = Self;
    fn from_options(options: Self) -> Self {
        options
    }
}

impl<R> crate::object::OptionsInfo for TableColumn<R> {
    const MEMBERS: &'static [PropInfo] = &[
        PropInfo { name: "key", values: &[], members: &[] },
        PropInfo { name: "header", values: &[], members: &[] },
        PropInfo { name: "accessor", values: &[], members: &[] },
        PropInfo { name: "render", values: &[], members: &[] },
        PropInfo { name: "width", values: &[], members: &[] },
        PropInfo { name: "align", values: &["\"start\"", "\"center\"", "\"end\"", "\"stretch\"", "\"baseline\""], members: &[] },
    ];
}

type RowFn<T, R> = Rc<dyn Fn(T, usize) -> R>;
type KeyFn<T> = Rc<dyn Fn(&T, usize) -> ListKey>;

/// What a Table's builder holds beside its element.
pub struct TableState<T: 'static> {
    pub(crate) columns: Option<Prop<Vec<TableColumn<T>>>>,
    pub(crate) data: Option<Collection<T>>,
    pub(crate) row_key: Option<KeyFn<T>>,
    pub(crate) empty: Option<TableCell>,
    pub(crate) on_row_click: Option<RowFn<T, ()>>,
}

impl<T> Default for TableState<T> {
    fn default() -> Self {
        Self { columns: None, data: None, row_key: None, empty: None, on_row_click: None }
    }
}

static LOOK: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::Direction, "column")
        .with(StyleKey::Width, "100%")
        .with(StyleKey::BorderWidth, 1)
        .with(StyleKey::BorderColor, ThemeColor::Border)
        .with(StyleKey::Radius, tokens::RADIUS_MD)
});

/// The tag of a table of `T`s.
#[doc(hidden)]
pub struct TableTag<T>(PhantomData<fn() -> T>);

static KIND: Kind = Kind { defaults: Some(|_| LOOK.clone()), ..Kind::block("Table", "column") };

impl<T: Record> Tag for TableTag<T> {
    type State = TableState<T>;

    fn kind() -> &'static Kind {
        &KIND
    }

    const INFO: &'static TagInfo = &TagInfo {
        name: "Table",
        props: &[ElementProps::<Self>::COMMON, ElementProps::<Self>::BASE, ElementProps::<Self>::ARIA, ElementProps::<Self>::OWN],
    };
}

pub type TableProps<T> = ElementProps<TableTag<T>>;

/// The props of a table tag (`Table`'s, `DataTable`'s), and `data` taking object literals of a
/// row type that is a `tarve::record!` (`<Table<Person> data={[{ name: "Ann" }]}>`).
macro_rules! table_props {
    ($tag:ident) => {
        $crate::surface::props! {
            impl $crate::elements::ElementProps<$tag<T>> where [T: $crate::components::Record] => OWN {
                /// The columns, their keys unique.
                {list: $crate::components::TableColumn<T>}
                pub fn columns(mut self, columns: impl $crate::IntoProp<$crate::Prop<Vec<$crate::components::TableColumn<T>>>>) -> Self {
                    self.state.columns = Some(columns.into_prop());
                    self
                }

                /// The rows, of a type that derives `PartialEq` (as `tarve::record!` does): a list, a
                /// signal or computed holding one (read in place), or a closure giving one. As `data`
                /// changes, a row kept by its key keeps its element and cells, their content built
                /// again only when its data changed, or its index while a column's cell is a closure's.
                pub fn data<M>(mut self, data: impl $crate::components::collection_selection::IntoCollection<T, M>) -> Self {
                    self.state.data = Some($crate::components::collection_selection::IntoCollection::into_collection(data));
                    self
                }

                /// A row's key (its index by default): its row is kept by it, and named
                /// `{id}-row-{key}`.
                pub fn rowKey<K: Into<$crate::components::ListKey>>(mut self, key: impl Fn(&T, usize) -> K + 'static) -> Self {
                    self.state.row_key = Some(::std::rc::Rc::new(move |row: &T, index| key(row, index).into()));
                    self
                }

                /// What shows while there are no rows ("No results.").
                pub fn empty<M>(mut self, empty: impl $crate::components::IntoTableEmpty<M>) -> Self {
                    self.state.empty = Some($crate::components::IntoTableEmpty::into_table_empty(empty));
                    self
                }

                /// A row was pressed: it, and its index.
                pub fn onRowClick(mut self, f: impl Fn(T, usize) + 'static) -> Self {
                    self.state.on_row_click = Some(::std::rc::Rc::new(f));
                    self
                }

                /// It shows its rows: children go nowhere, as in TSX.
                pub fn children<V: $crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
                    self
                }
            }
        }

        impl<T: $crate::components::Record + $crate::__private::FromOptions> $crate::__private::Member<{ $crate::__private::key("data") }>
            for $crate::elements::ElementProps<$tag<T>>
        {
            type Value = Vec<T>;
            type Output = Self;
            fn member(self, value: Vec<T>) -> Self {
                self.data(value)
            }
        }
    };
}
pub(crate) use table_props;

table_props!(TableTag);

#[allow(non_snake_case)]
pub fn Table<T: Record + ListEq>(props: TableProps<T>) -> Node {
    render(props)
}

fn sides(top: f64, right: f64, bottom: f64, left: f64) -> StyleValue {
    StyleValue::Sides(Shared::new(Sides { top: Some(top.into()), right: Some(right.into()), bottom: Some(bottom.into()), left: Some(left.into()) }))
}

fn bottom_border() -> StyleValue {
    StyleValue::Sides(Shared::new(Sides { bottom: Some(1.into()), ..Sides::default() }))
}

/// A cell's box in a column: its width (else a share of what is left), its padding, its alignment.
fn cell_style(width: &Option<StyleValue>, align: &Option<String>, vertical: f64) -> Style {
    let mut style = Style::new();
    if let Some(width) = width {
        style.set(StyleKey::Width, width.clone());
    } else {
        style.set(StyleKey::Flex, 1);
    }
    style
        .with(StyleKey::Padding, sides(vertical, 12.0, vertical, 12.0))
        .with(StyleKey::Align, align.clone().unwrap_or_else(|| "start".to_string()))
        .with(StyleKey::Justify, "center")
}

/// A column as the rows read it.
struct Cells<T: 'static> {
    style: Style,
    value: Option<Accessor<T>>,
}

/// The columns, checked as TSX checks them.
fn checked<T>(columns: Vec<TableColumn<T>>) -> Rc<Vec<TableColumn<T>>> {
    let mut keys: Vec<&str> = columns.iter().map(|column| column.key.as_str()).collect();
    keys.sort_unstable();
    keys.dedup();
    assert!(keys.len() == columns.len(), "Table column keys must be unique");
    Rc::new(columns)
}

/// A table tag's tree (`Table`'s and `DataTable`'s).
pub(crate) fn render<G: Tag<State = TableState<T>>, T: Record + ListItem>(props: ElementProps<G>) -> Node {
    props.render(|root, state| {
        let TableState { columns, data, row_key, empty, on_row_click } = state;
        let columns = Prop::given_or(columns, Vec::new()).map(checked);
        let id = app_id(root.key());
        let header = {
            let id = part(&id, "header");
            follow(columns.clone(), move |columns| {
                untrack(|| {
                    let headers: Vec<Node> = columns
                        .iter()
                        .map(|column| {
                            let (style, header) = (cell_style(&column.width, &column.align, 8.0), column.header.clone());
                            create(View, move |p| p.style(style).children(move || header_node(&header)))
                        })
                        .collect();
                    let id = id.clone();
                    create(Row, move |p| {
                        with_id(p, id)
                            .style(
                                Style::new()
                                    .with(StyleKey::MinHeight, 40)
                                    .with(StyleKey::BorderWidth, bottom_border())
                                    .with(StyleKey::BorderColor, ThemeColor::Border),
                            )
                            .children(move || headers)
                    })
                })
            })
        };
        root.children(header);
        let data = data.unwrap_or_default();
        let empty = Rc::new(RefCell::new(empty.unwrap_or_else(|| TableCell::from(NO_RESULTS))));
        // A change of the columns builds the rows again; a change of `data` keeps each row by its
        // key, building its cells' content again only when its data changed, or its index while a
        // column's cell is a closure's.
        root.children(follow(columns, move |columns| untrack(|| {
            let empty = {
                let (id, empty) = (part(&id, "empty"), empty.clone());
                move || {
                    let (id, empty) = (id.clone(), TableCell::again(&empty));
                    create(View, move |p| {
                        with_id(p, id)
                            .style(
                                Style::new()
                                    .with(StyleKey::MinHeight, 72)
                                    .with(StyleKey::Padding, 16)
                                    .with(StyleKey::Align, "center")
                                    .with(StyleKey::Justify, "center"),
                            )
                            .children(move || empty.into_cell())
                    })
                }
            };
            let cells: Rc<Vec<Cells<T>>> = Rc::new(
                columns
                    .iter()
                    .map(|column| Cells {
                        style: cell_style(&column.width, &column.align, 10.0),
                        value: column.render.clone().map(Accessor::Build).or_else(|| column.accessor.clone()),
                    })
                    .collect(),
            );
            // A field's cell never reads its row's index: only a closure's (`render`, a closure
            // `accessor`) may, which no look at it tells.
            let by_index = cells.iter().any(|column| matches!(column.value, Some(Accessor::Build(_))));
            let (id, on_row_click, rows_data, row_key) = (id.clone(), on_row_click.clone(), data.clone(), row_key.clone());
            let rows = move || {
                // Each row with what it shows: its data, its index, and whether a row follows it.
                let built: Built<Rc<str>, Shown<T>> = Built::default();
                let clickable = on_row_click.is_some();
                // Each row with its key and index: `For` keeps a row by its key (its element and its
                // cells'), and a kept row whose data, index or place as the last one changed is
                // brought up to date here, once the rows are read. A row read borrowed (a signal's)
                // is cloned only for a row built or changed.
                let each = {
                    let (data, row_key, built, cells) = (rows_data.clone(), row_key.clone(), built.clone(), cells.clone());
                    move || {
                        built.begin();
                        let mut changes = Vec::new();
                        // A row owned (what a closure gave) or borrowed: a changed or built row's
                        // `Rc` is the owned one, the one it showed when its data is the same, or a clone.
                        let mut each_row = |index: usize, divided: bool, given: Result<Rc<T>, &T>| {
                            let row: &T = match &given {
                                Ok(own) => own,
                                Err(row) => row,
                            };
                            let key: Rc<str> = match &row_key {
                                Some(row_key) => match row_key(row, index) {
                                    ListKey::Number(number) => crate::props::number(number).to_string().into(),
                                    ListKey::Text(text) => text.into(),
                                },
                                None => index.to_string().into(),
                            };
                            let mut made = None;
                            let changed = built.moved(&*key, |(was, at, below)| {
                                (**was != *row || *at != index || *below != divided).then(|| {
                                    let shown = match &given {
                                        Ok(own) => own.clone(),
                                        Err(_) if **was == *row => was.clone(),
                                        Err(_) => Rc::new(row.clone()),
                                    };
                                    made = Some(shown.clone());
                                    (shown, index, divided)
                                })
                            });
                            if let Some((owner, element, (was, at, below))) = changed {
                                changes.push((key.clone(), owner, element, made, *was != *row || (at != index && by_index), below != divided, at != index, index, divided));
                            }
                            let row = match given {
                                Ok(own) => Some(own),
                                Err(row) => (!built.holds(&*key)).then(|| Rc::new(row.clone())),
                            };
                            (key, (row, divided), index)
                        };
                        let rows = data.read(|rows| match rows {
                            Read::Owned(rows) => {
                                let last = rows.len().saturating_sub(1);
                                rows.into_iter().enumerate().map(|(index, item)| each_row(index, index < last, Ok(Rc::new(item)))).collect::<Vec<_>>()
                            }
                            Read::Fixed(rows) | Read::Held(rows) => {
                                let last = rows.len().saturating_sub(1);
                                rows.iter().enumerate().map(|(index, item)| each_row(index, index < last, Err(item))).collect()
                            }
                        });
                        for (key, owner, element, row, content, border, moved, index, divided) in changes {
                            if content {
                                let row = row.expect("a changed row is shown");
                                let held = dom::with(|dom| dom.get(element).map(|el| el.children.clone()).unwrap_or_default());
                                let cells = cells.clone();
                                built.again(&*key, owner, &held, move || cells.iter().map(|column| cell_content(column.value.as_ref(), &row, index)).collect());
                            }
                            if border {
                                dom::wrote(element, |dom| dom.replace_style(element, row_style(clickable, divided)));
                            }
                            if moved && clickable {
                                dom::wrote(element, |dom| dom.set_attr(element, &CONTROL, AttrValue::shared(row_control(index)), D_PROPS));
                            }
                        }
                        built.end();
                        rows
                    }
                };
                let (id, cells, on_row_click, data) = (id.clone(), cells.clone(), on_row_click.clone(), rows_data.clone());
                create(For, move |p| {
                    p.each(each).key(|(key, _, _): &Each<T>| key.clone()).kept_children(move |(key, (row, divided), index)| {
                        let row = row.unwrap_or_else(|| Rc::new(untrack(|| data.with(|rows| rows[index].clone()))));
                        let click = on_row_click.clone().map(|on_row_click| {
                            let (built, key) = (built.clone(), key.clone());
                            move |owner: Owner| {
                                if let Some((row, index)) = built.with_row(&*key, owner, |(row, index, _)| (T::clone(row), *index)) {
                                    on_row_click(row, index);
                                }
                            }
                        });
                        let (owner, node, record) = table_row(&row, index, divided, part(&id, format_args!("row-{key}")), &cells, click);
                        built.built_kept(key, owner, node.keys()[0], (row, index, divided), record);
                        node
                    })
                })
            };
            let data = data.clone();
            create(Show, move |p| p.when(move || data.with(|rows| !rows.is_empty())).fallback(empty).children(rows))
        })));
        root.into_node()
    })
}

/// What a row shows: its data, its index, and whether a row follows it (a border below).
type Shown<T> = (Rc<T>, usize, bool);

/// A row as `For` gets it: its key, its data (none when it is kept: read borrowed, not cloned) and
/// whether a row follows it, and its index.
type Each<T> = (Rc<str>, (Option<Rc<T>>, bool), usize);

/// A row's look, clickable or not, with a border below or not: one each, which every such row
/// holds.
fn row_style(clickable: bool, divided: bool) -> Style {
    static LOOKS: LazyLock<[Style; 4]> = LazyLock::new(|| {
        [(false, false), (false, true), (true, false), (true, true)].map(|(clickable, divided)| {
            let border = if divided { bottom_border() } else { StyleValue::from(0) };
            if clickable {
                Style::new()
                    .with(StyleKey::Direction, "row")
                    .with(StyleKey::MinHeight, 42)
                    .with(StyleKey::Radius, 0)
                    .with(StyleKey::BorderWidth, border)
                    .with(StyleKey::BorderColor, ThemeColor::Border)
                    .with(StyleKey::Background, "#00000000")
                    .with(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::Muted))
            } else {
                Style::new().with(StyleKey::MinHeight, 42).with(StyleKey::BorderWidth, border).with(StyleKey::BorderColor, ThemeColor::Border)
            }
        })
    });
    LOOKS[usize::from(clickable) * 2 + usize::from(divided)].clone()
}

/// What a pressable row says it is.
fn row_control(index: usize) -> ControlProps {
    ControlProps::new("button").label(format!("Row {}", index + 1))
}

/// A cell's content: what its column builds of the row.
fn cell_content<T: Record>(value: Option<&Accessor<T>>, row: &T, index: usize) -> Node {
    match value {
        Some(value) => value.cell(row, index),
        None => TableCell::Text(String::new()).into_cell(),
    }
}

/// A row as it shows `row` at `index`: the list brings it up to date as that changes (`render`).
/// Its cells' content is built under the owner it gives (`content_owned`), by `build_first`, so that
/// `Built::again` builds it again keeping its nodes and its components' state: what that kept.
fn table_row<T: Record>(row: &Rc<T>, index: usize, divided: bool, id: Option<Prop<String>>, columns: &[Cells<T>], click: Option<impl Fn(Owner) + 'static>) -> (Owner, Node, Content) {
    let (owner, (contents, record)) = content_owned(id.as_ref().is_some_and(Prop::is_dynamic), || {
        let owner = Owner::current().expect("a row of <For> has an owner");
        build_first(owner, || columns.iter().map(|column| cell_content(column.value.as_ref(), row, index)).collect::<Vec<Node>>())
    });
    let cells: Vec<Node> = columns
        .iter()
        .zip(contents)
        .map(|(column, content)| {
            let style = column.style.clone();
            create_at(View, move |p| p.style(style).children(move || content), 0)
        })
        .collect();
    let style = row_style(click.is_some(), divided);
    let node = match click {
        Some(click) => create_at(Pressable, move |p| with_id(p, id).control(row_control(index)).onClick(move |_| click(owner)).style(style).children(move || cells), 0),
        None => create_at(Row, move |p| with_id(p, id).style(style).children(move || cells), 0),
    };
    (owner, node, record)
}

#[cfg(test)]
mod tests {
    use crate::components::{CellValue, Record};
    use crate::prelude::*;
    use crate::testing::Headless;
    use std::cell::RefCell;
    use std::rc::Rc;

    // A row as `tarve::record!` writes it (which this crate's own modules cannot name): the options
    // type's `spread` goes unused here.
    #[allow(dead_code)]
    mod rows {
        crate::options! {
            #[derive(Clone, Debug, PartialEq)]
            pub struct Person { pub name: String, pub age: f64, pub member: bool }
        }
    }
    use rows::Person;

    impl Record for Person {
        fn field(&self, key: &str) -> CellValue<'_> {
            match key {
                "name" => (&self.name).into(),
                "age" => self.age.into(),
                "member" => self.member.into(),
                _ => CellValue::None,
            }
        }
    }

    // `record!`'s fields, read directly where markup gives `accessor` a field.
    macro_rules! fields {
        ($($field:ident: $type:ty),*) => {$(
            impl crate::__private::HasField<{ crate::__private::key(stringify!($field)) }> for Person {
                type Value = $type;
                fn get(&self) -> &$type {
                    &self.$field
                }
            }
        )*};
    }
    fields!(name: String, age: f64, member: bool);

    fn people() -> Vec<Person> {
        vec![Person { name: "Ann".into(), age: 31.0, member: true }, Person { name: "Bo".into(), age: 0.0, member: false }]
    }

    #[test]
    fn a_field_accessor_reads_it_directly_and_a_name_by_record_field() {
        use crate::__private::{HasField, key};
        #[derive(Clone, PartialEq)]
        struct Direct {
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
        let cell = |mut view: Headless| view.document()["root"]["children"][0]["children"][1]["children"][0]["children"][0]["text"].clone();
        let rows = || vec![Direct { name: "Ann".into() }];
        assert_eq!(cell(Headless::new(move || view! { <Table<Direct> data={rows()} columns={[{ key: "name", header: "Name", accessor: "name" }]} /> }, None)), "Ann");
        assert_eq!(cell(Headless::new(move || view! { <Table<Direct> data={rows()} columns={vec![TableColumn::new("name", "Name").accessor("name")]} /> }, None)), "by name");
    }

    #[test]
    fn rows_are_buttons_while_on_row_click_is_set() {
        let clicked = Rc::new(RefCell::new(Vec::new()));
        let seen = clicked.clone();
        let mut view = Headless::new(
            move || {
                let seen = seen.clone();
                view! {
                    <Table<Person> id="people"
                        columns={[{ key: "name", header: "Name", accessor: "name" }, { key: "age", header: "Age", accessor: "age", width: 60, align: "end" }]}
                        data={[{ name: "Ann", age: 31, member: true }, { name: "Bo", age: 0, member: false }]}
                        rowKey={move |row: &Person, _| row.name.clone()}
                        onRowClick={move |row: Person, index| seen.borrow_mut().push((row.name, index))} />
                }
            },
            None,
        );
        let document = view.document();
        let table = &document["root"]["children"][0];
        assert_eq!(table["children"][0]["id"], "people-header");
        assert_eq!(table["children"][0]["children"][0]["children"][0]["text"], "Name");
        assert_eq!(table["children"][1]["id"], "people-row-Ann");
        assert_eq!(table["children"][1]["kind"], "pressable");
        assert_eq!(table["children"][2]["children"][1]["children"][0]["text"], "0");
        assert_eq!(table["children"][2]["control"]["label"], "Row 2");
        view.fire(&[0, 2], "onClick", &[]).unwrap();
        assert_eq!(*clicked.borrow(), [("Bo".to_string(), 1)]);
    }

    #[test]
    fn a_cell_is_its_render_else_its_accessor() {
        let mut view = Headless::new(
            || {
                view! {
                    <Table<Person> id="people" data={people()} columns={vec![
                        TableColumn::new("member", "Member").accessor("member"),
                        TableColumn::new("age", "Age").accessor(|row: &Person, index| {
                            let (id, age) = (format!("age-{index}"), row.age.to_string());
                            view! { <Text id={id}>{age}</Text> }
                        }),
                        TableColumn::new("name", "Name").accessor("name").render(|row: &Person, _| {
                            let id = format!("name-{}", row.name);
                            view! { <Text id={id}>"x"</Text> }
                        }),
                        TableColumn::new("none", "None"),
                    ]} />
                }
            },
            None,
        );
        let document = view.document();
        let row = &document["root"]["children"][0]["children"][1];
        assert_eq!(row["children"][0]["children"][0]["text"], "true");
        assert_eq!(row["children"][1]["children"][0]["id"], "age-0");
        assert_eq!(row["children"][2]["children"][0]["id"], "name-Ann");
        assert_eq!(row["children"][3]["children"][0]["text"], "");
    }

    #[test]
    fn no_rows_show_empty_and_rows_follow_data() {
        let data = signal(Vec::<Person>::new());
        let mut view = Headless::new(
            move || view! { <Table<Person> columns={[{ key: "name", header: "Name", accessor: "name" }]} data={data} /> },
            None,
        );
        let table = |view: &mut Headless| view.document()["root"]["children"][0].clone();
        assert_eq!(table(&mut view)["children"][1]["children"][0]["text"], "No results.");
        data.set(people());
        view.advance(std::time::Duration::ZERO);
        let shown = table(&mut view);
        assert_eq!(shown["children"].as_array().map(Vec::len), Some(3));
        assert_eq!(shown["children"][1]["kind"], "row");
    }

    #[test]
    fn a_rows_reactive_id_follows_after_its_data_changed() {
        let (id, data) = (signal(String::from("t")), signal(people()));
        let mut view = Headless::new(
            move || view! { <Table<Person> id={move || id.get()} columns={[{ key: "name", header: "Name", accessor: "name" }]} data={data} rowKey={|row: &Person, _| row.name.clone()} /> },
            None,
        );
        data.update(|rows| rows[0].age = 40.0);
        view.advance(std::time::Duration::ZERO);
        id.set(String::from("u"));
        view.advance(std::time::Duration::ZERO);
        let rows = view.document()["root"]["children"][0]["children"].as_array().unwrap().iter().skip(1).map(|row| row["id"].clone()).collect::<Vec<_>>();
        assert_eq!(rows, ["u-row-Ann", "u-row-Bo"]);
    }

    /// A change of `data` keeps the row and cells of every key kept, and builds a cell's content
    /// again only where its row's data changed, or its index for a closure's cell; the table then
    /// shows what a fresh mount of the new rows shows.
    #[test]
    fn a_change_of_data_builds_only_the_rows_it_changes() {
        use crate::components::popover::testing::differ;
        use std::cell::Cell;
        use std::collections::HashSet;
        const N: usize = 1000;
        let built = Rc::new(Cell::new(0));
        let table = |data: Signal<Vec<Person>>, built: Rc<Cell<usize>>| {
            move || {
                let built = built.clone();
                let columns = vec![TableColumn::new("name", "Name").render(move |row: &Person, _| {
                    built.set(built.get() + 1);
                    let name = row.name.clone();
                    view! { <Text>{name}</Text> }
                })];
                // No id: the fresh mount beside it would find its ids taken.
                view! { <Table<Person> columns={columns} data={data} rowKey={|row: &Person, _| row.name.clone()} /> }
            }
        };
        // The ids of the rows and of their cells.
        let elements = |app: &mut Headless| {
            let document = app.document();
            let mut ids = HashSet::new();
            for row in document["root"]["children"][0]["children"].as_array().into_iter().flatten().skip(1) {
                ids.insert(row["id"].as_str().unwrap_or_default().to_string());
                for cell in row["children"].as_array().into_iter().flatten() {
                    ids.insert(cell["id"].as_str().unwrap_or_default().to_string());
                }
            }
            ids
        };
        let names = |rows: &Vec<Person>| rows.iter().map(|row| row.name.clone()).collect::<HashSet<_>>();
        let person = |index: usize| Person { name: format!("P{index}"), age: index as f64, member: false };
        let data = signal((0..N).map(person).collect::<Vec<_>>());
        let mut app = Headless::new(table(data, built.clone()), None);
        assert_eq!(built.replace(0), N);
        let mut before = elements(&mut app);
        type Step = (&'static str, fn(&mut Vec<Person>), usize);
        let steps: [Step; 5] = [
            ("one row changed", |rows| rows[N / 2].age = -1.0, 1),
            ("one appended (the last before it only takes a border)", |rows| rows.push(Person { name: "new".into(), age: 0.0, member: true }), 1),
            ("one removed from the middle (the rows after it move up)", |rows| {
                rows.remove(N / 2);
            }, N / 2),
            ("reversed", |rows| rows.reverse(), N),
            ("cleared", |rows| rows.clear(), 0),
        ];
        for (step, change, builds) in steps {
            let names_before = data.with(names);
            data.update(change);
            app.advance(std::time::Duration::ZERO);
            assert_eq!(built.replace(0), builds, "{step}: cells built");
            let after = elements(&mut app);
            let kept = data.with(names).intersection(&names_before).count();
            assert_eq!(before.intersection(&after).count(), 2 * kept, "{step}: every kept key keeps its row and its cell, and only those");
            before = after;
            let mut fresh = Headless::new(table(signal(data.get()), Rc::default()), None);
            let mut differences = Vec::new();
            differ(&app.document()["root"], &fresh.document()["root"], "root", &mut differences);
            assert!(differences.is_empty(), "{step}: as a fresh mount shows: {differences:?}");
        }
    }

    /// A row that only moves keeps its cells' content while every column is a field (which never
    /// reads the index); a closure's cell, which may, is built again and shows its new index.
    #[test]
    fn a_moved_row_builds_its_cells_again_only_for_a_closure() {
        use crate::components::popover::testing::{live, same_as_fresh};
        let rows = || vec![Person { name: "Ann".into(), age: 31.0, member: true }, Person { name: "Bo".into(), age: 0.0, member: false }, Person { name: "Cy".into(), age: 5.0, member: true }];
        let content = |name: &str| {
            crate::dom::with(|dom| {
                let row = dom.key_of(&format!("t-row-{name}")).expect("the row shows");
                dom.get(row).unwrap().children.iter().flat_map(|&cell| dom.get(cell).unwrap().children.clone()).collect::<Vec<_>>()
            })
        };
        for closure in [false, true] {
            let table = move |data: Prop<Vec<Person>>| {
                let mut columns = vec![TableColumn::new("name", "Name").accessor("name"), TableColumn::new("age", "Age").accessor("age")];
                if closure {
                    columns.push(TableColumn::new("at", "At").render(|_: &Person, index| index.to_string()));
                }
                view! { <Table<Person> id="t" columns={columns} data={data} rowKey={|row: &Person, _| row.name.clone()} /> }
            };
            let (mut app, data) = live(rows(), move |data| table(crate::props::IntoProp::into_prop(data)));
            let before = content("Bo");
            data.update(|rows| {
                rows.remove(0);
            });
            app.advance(std::time::Duration::ZERO);
            assert_eq!(content("Bo") == before, !closure, "closure column {closure}: Bo moved up, its cells built again only for a closure");
            let now = data.get();
            same_as_fresh(app, move || table(Prop::Static(now)));
        }
    }

    #[test]
    fn a_table_of_nothing_shows_its_empty() {
        let mut view = Headless::new(|| view! { <Table<()> columns={[{ key: "x", header: "X" }]} data={[]} empty={<Text>"No rows"</Text>} /> }, None);
        assert_eq!(view.document()["root"]["children"][0]["children"][1]["children"][0]["text"], "No rows");
    }

    /// Markup given as `empty` shows each time the rows run out, as TSX mounts the element again.
    #[test]
    fn its_markup_empty_shows_each_time_the_rows_run_out() {
        let data = signal(Vec::<Person>::new());
        let mut view = Headless::new(
            move || view! { <Table<Person> columns={[{ key: "name", header: "Name", accessor: "name" }]} data={data} empty={<Text>"No rows"</Text>} /> },
            None,
        );
        let empty = |view: &mut Headless| view.document()["root"]["children"][0]["children"][1]["children"][0]["text"].clone();
        assert_eq!(empty(&mut view), "No rows");
        data.set(people());
        view.advance(std::time::Duration::ZERO);
        data.set(Vec::new());
        view.advance(std::time::Duration::ZERO);
        assert_eq!(empty(&mut view), "No rows");
    }

    #[test]
    fn its_empty_is_text_a_number_or_a_bool() {
        let empty = |mut view: Headless| view.document()["root"]["children"][0]["children"][1]["children"][0]["text"].clone();
        assert_eq!(empty(Headless::new(|| view! { <Table<()> columns={[{ key: "x", header: "X" }]} data={[]} empty={2} /> }, None)), "2");
        assert_eq!(empty(Headless::new(|| view! { <Table<()> columns={[{ key: "x", header: "X" }]} data={[]} empty="none" /> }, None)), "none");
        assert_eq!(empty(Headless::new(|| view! { <Table<()> columns={[{ key: "x", header: "X" }]} data={[]} empty={true} /> }, None)), "true");
        assert_eq!(empty(Headless::new(|| view! { <Table<()> columns={[{ key: "x", header: "X" }]} data={[]} empty="" /> }, None)), "");
        // TSX `empty = "No results."`: left out, fixed or not, it is the default.
        assert_eq!(empty(Headless::new(|| view! { <Table<()> columns={[{ key: "x", header: "X" }]} data={[]} empty={None::<String>} /> }, None)), "No results.");
        assert_eq!(empty(Headless::new(|| view! { <Table<()> columns={[{ key: "x", header: "X" }]} data={[]} empty={Prop::maybe(|| None::<String>)} /> }, None)), "No results.");
    }

    #[test]
    fn its_props_follow_signals() {
        use crate::components::sheet::assert_follows;
        let name = || TableColumn::new("name", "Name").accessor("name");
        assert_follows(Vec::new(), people(), move |data| view! { <Table<Person> id="t" columns={vec![name()]} data={data} /> });
        assert_follows(vec![name()], vec![name(), TableColumn::new("age", "Age").accessor("age").width(60)], |columns| {
            view! { <Table<Person> id="t" columns={columns} data={people()} /> }
        });
        assert_follows(String::from("None yet"), String::from("Nothing"), move |empty| view! { <Table<Person> id="t" columns={vec![name()]} data={Vec::new()} empty={empty} /> });
        assert_follows(2.0, 3.0, |empty: Prop<f64>| view! { <Table<()> id="t" columns={[{ key: "x", header: "X" }]} data={[]} empty={empty} /> });
        assert_follows(false, true, |empty: Prop<bool>| view! { <Table<()> id="t" columns={[{ key: "x", header: "X" }]} data={[]} empty={empty} /> });
        let shown = signal(String::from("None yet"));
        let mut view = Headless::new(move || view! { <Table<Person> columns={vec![name()]} data={Vec::new()} empty={move || shown.get()} /> }, None);
        shown.set(String::from("Nothing"));
        view.advance(std::time::Duration::ZERO);
        assert_eq!(view.document()["root"]["children"][0]["children"][1]["children"][0]["text"], "Nothing");
    }

    #[test]
    #[should_panic(expected = "Table column keys must be unique")]
    fn column_keys_are_unique() {
        Headless::new(|| view! { <Table<Person> columns={vec![TableColumn::new("a", "A"), TableColumn::new("a", "B")]} data={people()} /> }, None);
    }
}
