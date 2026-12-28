//! HTML tables (html-elements.ts `expandTable`): a CSS grid of auto columns as wide as its content,
//! `border-spacing` 2px and cell padding 1px. Its rows and row groups hold no nodes of their own:
//! each `<td>`/`<th>` is a cell of the grid, spanning `colSpan` columns and `rowSpan` rows, a header
//! cell (`<th>`, or any in `<thead>`) bold and centred. A `<caption>` is centred above it, and text
//! straight in a table, row group or row stands before it (the HTML parser's foster parenting).
//!
//! Rows and row groups are fragments in place, so the grid lists the cells through them and through
//! the regions (`For`, `Show`, a closure) holding them: a region's run relists the cells, and the
//! table counts its columns again (`Kind::arrange`). What a cell takes of its row and row group (a
//! header's look, the row's background, `inert`) it reads from them as it compiles. Text and
//! misplaced elements a region holds stay where they are.
//!
//! Overflow that scrolls makes the column around it the scroll area (`scroll_area`, as TSX's
//! around the column it builds): the table's id, ARIA, handlers and ref go to it, and its box's
//! style; the grid is `{id}-content`, with the content's style.
use super::Html;
use super::html_global::{block_node, own_dir};
use super::scroll_area::{self, box_finish, scroll_box};
use crate::components::{ColumnTag, TextTag};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{D_PROPS, D_STYLE, Dom, El, ElKind, Element, Key, Node, SCROLL_CONTENT};
use crate::elements::{CONTROL, ControlProps, ElementProps, Tag, attrs, tag};
use crate::props::{IntoProp, Prop};
use crate::reactive::effect;
use crate::style::{Style, StyleKey};
use crate::surface::props;
use crate::view::View;
use std::sync::LazyLock;
use tarve_native::host::{Node as NativeNode, NodeStyle};

static GRID: LazyLock<Style> = LazyLock::new(|| {
    Style::new().with(StyleKey::Display, "grid").with(StyleKey::Gap, 2).with(StyleKey::Padding, 2).with(StyleKey::Justify, "start")
});
static CELL: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Padding, 1).with(StyleKey::Justify, "center"));
static CAPTIONED: LazyLock<Style> =
    LazyLock::new(|| Style::new().with(StyleKey::Display, "grid").with(StyleKey::Columns, "auto").with(StyleKey::Justify, "start"));
static CAPTION: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::TextAlign, "center").with(StyleKey::Width, "100%"));
static HEADER_TEXT: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::FontWeight, 700).with(StyleKey::TextAlign, "center"));
static DATA_TEXT: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::TextAlign, "start"));
static START: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Align, "start"));

static COL_SPAN: AttrDef = AttrDef { name: "colSpan", apply: |_, _| {} };
static ROW_SPAN: AttrDef = AttrDef { name: "rowSpan", apply: |_, _| {} };
/// What a row group or row is (`thead`, `tbody`, `tfoot`, `tr`): a fragment holding its rows or
/// cells.
static SECTION: AttrDef = AttrDef { name: "tableSection", apply: |_, _| {} };
/// The caption shown above the grid (a `Key`): its text names the grid.
static CAPTIONED_BY: AttrDef = AttrDef { name: "captionedBy", apply: |_, _| {} };

fn span(el: &El, def: &AttrDef) -> f64 {
    el.attr(def.name).and_then(AttrValue::as_number).unwrap_or(1.0)
}

fn is_section(el: &El, name: &str) -> bool {
    el.attr(SECTION.name).is_some_and(|section| section.as_text() == name)
}

fn inert(el: &El) -> bool {
    el.attr(attrs::INERT.name).is_some_and(AttrValue::as_bool)
}

/// The rows and row groups from `at` up, nearest first, to the element holding them.
fn holders(dom: &Dom, at: Option<Key>) -> impl Iterator<Item = &El> {
    std::iter::successors(at.and_then(|key| dom.get(key)), |el| el.parent.and_then(|parent| dom.get(parent)))
        .take_while(|el| matches!(el.kind, ElKind::Fragment(_)))
        .filter(|el| el.attr(SECTION.name).is_some())
}

/// The element holding `key` through fragments.
fn host(dom: &Dom, key: Key) -> Option<Key> {
    dom.get(key).and_then(|el| el.parent).and_then(|parent| dom.nearest_element(parent))
}

fn is_cell(el: &El) -> bool {
    el.element_kind().is_some_and(|kind| matches!(kind.name, "td" | "th"))
}

/// The elements under `key` through fragments (a row's cells, a row group's).
fn elements_in(dom: &Dom, key: Key, out: &mut Vec<Key>) {
    for &child in dom.get(key).map(|el| el.children.as_slice()).unwrap_or_default() {
        match dom.get(child).map(|el| el.kind) {
            Some(ElKind::Fragment(_)) => elements_in(dom, child, out),
            Some(ElKind::Element(_)) => out.push(child),
            _ => {}
        }
    }
}

/// Each row under `children` through fragments, as its cells' `(colSpan, rowSpan)`.
fn spans(dom: &Dom, children: &[Key], out: &mut Vec<Vec<(f64, f64)>>) {
    for &child in children {
        let Some(el) = dom.get(child).filter(|el| matches!(el.kind, ElKind::Fragment(_))) else {
            continue;
        };
        if is_section(el, "tr") {
            let mut cells = Vec::new();
            elements_in(dom, child, &mut cells);
            out.push(cells.iter().filter_map(|cell| dom.get(*cell)).filter(|cell| is_cell(cell)).map(|cell| (span(cell, &COL_SPAN), span(cell, &ROW_SPAN))).collect());
        } else {
            spans(dom, &el.children, out);
        }
    }
}

/// A grid of as many auto columns as its widest row takes, unless its style sets its columns.
fn grid_look(dom: &Dom, el: &El, mut style: Style) -> Style {
    if !style.contains(StyleKey::Columns) {
        let mut rows = Vec::new();
        spans(dom, &el.children, &mut rows);
        style.set(StyleKey::Columns, format!("repeat({}, auto)", column_count(&rows)));
    }
    style
}

fn cell_look(el: &El) -> Style {
    let mut style = CELL.clone();
    let (columns, rows) = (span(el, &COL_SPAN), span(el, &ROW_SPAN));
    if columns > 1.0 {
        style.set(StyleKey::GridColumn, format!("span {}", crate::props::number(columns)));
    }
    if rows > 1.0 {
        style.set(StyleKey::GridRow, format!("span {}", crate::props::number(rows)));
    }
    style
}

/// A cell takes its row's background under its own.
fn cell_prepare(dom: &Dom, el: &El, mut style: Style) -> Style {
    if !style.contains(StyleKey::Background)
        && let Some(row) = holders(dom, el.parent).next().filter(|row| is_section(row, "tr"))
        && let Some(background) = row.own_style().get(StyleKey::Background)
    {
        style.set(StyleKey::Background, background.clone());
    }
    style
}

/// A cell's content as a text: bold and centred in a header (a `<th>`, or a cell in a `<thead>`).
fn cell_text_look(dom: &Dom, el: &El, style: Style) -> Style {
    let cell = el.parent.and_then(|cell| dom.get(cell));
    let header = cell.is_some_and(|cell| {
        cell.element_kind().is_some_and(|kind| kind.name == "th") || holders(dom, cell.parent).any(|holder| is_section(holder, "thead"))
    });
    if header { HEADER_TEXT.clone().overlay(&style) } else { DATA_TEXT.clone().overlay(&style) }
}

/// The grid takes its id and ARIA (its `inert` goes to the column around it), and is a `grid`
/// named by its caption's text as it is now.
fn grid_finish(dom: &Dom, el: &El, node: &mut NativeNode, _: &mut Style) {
    block_node(el, node);
    node.inert = false;
    let mut label = String::new();
    if let Some(caption) = el.attr(CAPTIONED_BY.name).and_then(|caption| caption.get::<Key>()) {
        text_of(dom, *caption, &mut label);
    }
    let control = ControlProps { label: if label.is_empty() { "Table".into() } else { label.into() }, ..ControlProps::new("grid") };
    (CONTROL.apply)(&AttrValue::shared(control), node);
}

/// A caption's text changed: the grid beside it is named again.
fn caption_arrange(dom: &mut Dom, key: Key) {
    let grid = dom.get(key).and_then(|el| el.parent).and_then(|parent| dom.get(parent)).and_then(|parent| parent.children.get(1).copied());
    if let Some(grid) = grid.filter(|grid| dom.get(*grid).and_then(El::element_kind).is_some_and(|kind| std::ptr::eq(kind, <Table as Tag>::kind()))) {
        dom.mark(grid, D_PROPS);
    }
}

/// A cell's id, ARIA and `inert`, and its row's or row group's `inert`.
fn cell_finish(dom: &Dom, el: &El, node: &mut NativeNode, _: &mut Style) {
    block_node(el, node);
    node.inert |= holders(dom, el.parent).any(inert);
}

/// A caption keeps only its `inert`: its text is centred over the table's width.
fn caption_finish(_: &Dom, el: &El, node: &mut NativeNode, _: &mut Style) {
    let mut caption = NativeNode::blank(node.id.clone(), node.kind_name(), NodeStyle::default());
    caption.inert = inert(el);
    *node = caption;
}

/// The column around a table (through its caption's box, and its scroll area's content).
fn column_of(dom: &Dom, key: Key) -> Option<Key> {
    let el = dom.get(key)?;
    let mut at = el.parent?;
    if el.attr(CAPTIONED_BY.name).is_some() {
        at = dom.get(at)?.parent?;
    }
    if dom.get(at)?.flags & SCROLL_CONTENT != 0 {
        at = dom.get(at)?.parent?;
    }
    Some(at)
}

static TABLE_BOX: Kind = scroll_box("table", None, box_finish);

tag!(
    Table,
    "table",
    Kind {
        defaults: Some(|_| GRID.clone()),
        overflow: Some(scroll_area::content_style),
        scroll_box: Some(&TABLE_BOX),
        scroll_holder: Some(column_of),
        prepare: Some(grid_look),
        finish: Some(grid_finish),
        arrange: Some(|dom, key| dom.mark(key, D_STYLE)),
        ..Kind::block("table", "view")
    },
    [TABLE, HTML]
);
tag!(
    Caption,
    "caption",
    Kind { prepare: Some(|_, _, _| CAPTION.clone()), finish: Some(caption_finish), arrange: Some(caption_arrange), ..Kind::text("caption") },
    [TABLE, HTML]
);
tag!(Thead, "thead", Kind::block("thead", "view"), [TABLE, HTML]);
tag!(Tbody, "tbody", Kind::block("tbody", "view"), [TABLE, HTML]);
tag!(Tfoot, "tfoot", Kind::block("tfoot", "view"), [TABLE, HTML]);
tag!(Tr, "tr", Kind::block("tr", "view"), [TABLE, HTML]);
tag!(Td, "td", Kind { defaults: Some(cell_look), prepare: Some(cell_prepare), finish: Some(cell_finish), ..Kind::block("td", "view") }, [TABLE, HTML, CELL]);
tag!(Th, "th", Kind { defaults: Some(cell_look), prepare: Some(cell_prepare), finish: Some(cell_finish), ..Kind::block("th", "view") }, [TABLE, HTML, CELL]);

/// A cell's content made a text.
static CELL_TEXT: Kind = Kind { prepare: Some(cell_text_look), ..Kind::text("Text") };

impl Html for Table {}
impl Html for Caption {}
impl Html for Thead {}
impl Html for Tbody {}
impl Html for Tfoot {}
impl Html for Tr {}
own_dir!(Td, Th);

/// What a table holds, sorted out of its markup.
#[derive(Default)]
struct Parts {
    caption: Option<Key>,
    /// Text that is no table content, moved before it.
    fostered: Vec<Key>,
    /// What the table shows nothing of (blank text, misplaced elements).
    dropped: Vec<Key>,
    /// The table and the rows and row groups that lose children, with those they keep.
    kept: Vec<(Key, Vec<Key>)>,
}

fn kind_name(dom: &Dom, key: Key) -> Option<&'static str> {
    dom.get(key).and_then(El::element_kind).map(|kind| kind.name)
}

/// `key`'s children as table content (html-elements.ts `elements`): its elements and regions, and
/// each run of text between them fostered when it holds more than white space, dropped when not.
fn elements(dom: &Dom, key: Key, parts: &mut Parts) -> Vec<Key> {
    let mut out = Vec::new();
    let mut run: Vec<Key> = Vec::new();
    let end = |run: &mut Vec<Key>, parts: &mut Parts| {
        let blank = run.iter().all(|key| dom.get(*key).is_none_or(|el| el.text.chars().all(|c| matches!(c, '\t' | '\n' | '\x0c' | '\r' | ' '))));
        if blank { parts.dropped.append(run) } else { parts.fostered.append(run) }
    };
    for &child in dom.get(key).map(|el| el.children.as_slice()).unwrap_or_default() {
        match dom.get(child).map(|el| el.kind) {
            Some(ElKind::Text) => run.push(child),
            Some(_) => {
                end(&mut run, parts);
                out.push(child);
            }
            None => {}
        }
    }
    end(&mut run, parts);
    out
}

/// Sorts out what `key` (the table, or a row group in it) holds as its markup wrote it; a region's
/// content stays as it is.
fn collect(dom: &Dom, key: Key, parts: &mut Parts) {
    let mut kept = Vec::new();
    for child in elements(dom, key, parts) {
        let Some(el) = dom.get(child) else {
            continue;
        };
        if kind_name(dom, child) == Some("caption") {
            parts.caption = Some(child);
            continue;
        }
        kept.push(child);
        match el.kind {
            ElKind::Fragment(_) if is_section(el, "tr") => {
                let mut cells = Vec::new();
                for cell in elements(dom, child, parts) {
                    match dom.get(cell) {
                        Some(el) if is_cell(el) || matches!(el.kind, ElKind::Fragment(_)) => cells.push(cell),
                        _ => parts.dropped.push(cell),
                    }
                }
                if cells != el.children {
                    parts.kept.push((child, cells));
                }
            }
            ElKind::Fragment(_) if el.attr(SECTION.name).is_some() => collect(dom, child, parts),
            ElKind::Fragment(_) => {}
            _ => panic!("tarve: table children must be caption, thead, tbody, tfoot or tr"),
        }
    }
    if dom.get(key).is_some_and(|el| el.children != kept) {
        parts.kept.push((key, kept));
    }
}

/// How many columns the widest row takes, counting `colSpan` and cells spanning down from rows
/// above; each cell is its `(colSpan, rowSpan)`.
fn column_count(rows: &[Vec<(f64, f64)>]) -> usize {
    let whole = |span: f64| span.max(0.0) as usize;
    let mut columns = 1;
    let mut carried: Vec<usize> = Vec::new();
    for row in rows {
        let width: usize = row.iter().map(|(across, _)| whole(*across)).sum();
        let pending = carried.iter().filter(|left| **left > 0).count();
        columns = columns.max(width + pending);
        for left in &mut carried {
            *left = left.saturating_sub(1);
        }
        for (across, down) in row {
            if whole(*down) > 1 {
                carried.extend(std::iter::repeat_n(whole(*down) - 1, whole(*across)));
            }
        }
    }
    columns
}

/// The text under `key`, in order.
fn text_of(dom: &Dom, key: Key, out: &mut String) {
    dom.walk(key, &mut |_, el| {
        if el.is_text() {
            out.push_str(&el.text);
        }
    });
}

/// A cell's content: one component as it is, anything else a text.
fn cell_content(cell: Key) {
    let (children, alone) = crate::dom::with(|dom| {
        let children = dom.get(cell).map(|el| el.children.clone()).unwrap_or_default();
        let component = match children.as_slice() {
            [only] => dom.get(*only).and_then(El::element_kind).is_some_and(|kind| kind.name.starts_with(char::is_uppercase)),
            _ => false,
        };
        (children, component)
    });
    if alone {
        return;
    }
    let text = Element::new(&CELL_TEXT);
    let text_key = text.key();
    crate::dom::with(|dom| {
        dom.replace_children(cell, Vec::new());
        dom.append(text_key, &children);
    });
    let node = text.into_node();
    crate::dom::with(|dom| dom.append(cell, &node.into_keys()));
}

/// The table's markup sorted out: a grid of its cells through its rows and row groups; what
/// stands around the grid (fostered text, a caption) in a column with it.
fn lay_out(table: Element) -> Node {
    let key = table.key();
    let parts = crate::dom::with(|dom| {
        let mut parts = Parts::default();
        collect(dom, key, &mut parts);
        parts
    });
    crate::dom::with(|dom| {
        for (parent, kept) in parts.kept {
            dom.replace_children(parent, kept);
        }
    });
    crate::dom::dispose(&parts.dropped);
    // The column around the grid takes the table's `inert`.
    let inert = table.watched(inert);
    let mut table = table.into_node();
    if let Some(caption) = parts.caption {
        let captioned = Element::new(<crate::components::ViewTag as Tag>::kind());
        crate::dom::with(|dom| dom.write_style(captioned.key(), &CAPTIONED));
        let shown = shown_caption(caption);
        let shown_key = shown.keys()[0];
        crate::dom::with(|dom| dom.set_attr(key, &CAPTIONED_BY, AttrValue::shared(shown_key), 0));
        captioned.children(shown);
        captioned.children(table);
        table = captioned.into_node();
    }
    let column = Element::new(<ColumnTag as Tag>::kind());
    crate::dom::with(|dom| dom.write_style(column.key(), &START));
    column.attr(&attrs::INERT, inert);
    if !parts.fostered.is_empty() {
        let before = Element::new(<TextTag as Tag>::kind());
        before.children(Node::from_keys(parts.fostered));
        column.children(before.into_node());
    }
    column.children(table);
    // Overflow it scrolls by now makes the column its scroll area before its first node.
    crate::dom::with(|dom| scroll_area::settle(dom, key));
    column.into_node()
}

/// What shows of `caption`: a caption of its own holding its content and taking its `inert`. The
/// caption written stays, an empty fragment in it, for its props: its style and classes, as later
/// bindings write them too, show nowhere.
fn shown_caption(caption: Key) -> Node {
    let shown = Element::new(<Caption as Tag>::kind());
    shown.attr(&attrs::INERT, crate::dom::watched(caption, inert));
    crate::dom::with(|dom| {
        let content = dom.get(caption).map(|el| el.children.clone()).unwrap_or_default();
        dom.replace_children(caption, Vec::new());
        if let Some(el) = dom.get_mut(caption) {
            el.kind = ElKind::Fragment(None);
        }
        dom.append(shown.key(), &content);
        dom.append(shown.key(), &[caption]);
    });
    shown.into_node()
}

/// A table: a grid of its cells, as wide as its content.
pub fn table(props: ElementProps<Table>) -> Node {
    props.render(|el, ()| lay_out(el))
}

/// A table's caption, centred above it.
pub fn caption(props: ElementProps<Caption>) -> Node {
    props.into_node()
}

/// A row or row group: a fragment holding its cells or rows in the table's grid. Its cells follow
/// a reactive `inert` (and a row's background).
fn holder<T: Tag>(props: ElementProps<T>, name: &'static str) -> Node {
    props.render(|el, _| {
        let key = el.key();
        crate::dom::with(|dom| {
            dom.set_attr(key, &SECTION, name.into(), 0);
            if let Some(el) = dom.get_mut(key) {
                el.kind = ElKind::Fragment(None);
            }
        });
        let inert = el.watched(inert);
        let background = if name == "tr" { el.watched(|el| el.own_style().get(StyleKey::Background).cloned()) } else { Prop::Static(None) };
        if inert.is_dynamic() || background.is_dynamic() {
            effect(move || {
                inert.get();
                background.get();
                crate::dom::with(|dom| {
                    let mut cells = Vec::new();
                    elements_in(dom, key, &mut cells);
                    for cell in cells {
                        dom.element_changed(cell, D_STYLE | D_PROPS);
                    }
                });
            });
        }
        el.into_node()
    })
}

/// A table's header rows: their cells are headers.
pub fn thead(props: ElementProps<Thead>) -> Node {
    holder(props, "thead")
}

/// A table's body rows.
pub fn tbody(props: ElementProps<Tbody>) -> Node {
    holder(props, "tbody")
}

/// A table's footer rows.
pub fn tfoot(props: ElementProps<Tfoot>) -> Node {
    holder(props, "tfoot")
}

/// A row of a table.
pub fn tr(props: ElementProps<Tr>) -> Node {
    holder(props, "tr")
}

/// A cell: its content a text unless it is one component. Its table counts its columns again
/// when a reactive span changes.
fn cell<T: Tag>(props: ElementProps<T>) -> Node {
    props.render(|el, _| {
        let key = el.key();
        cell_content(key);
        if let spans @ Prop::Dynamic(_) = el.watched(|el| (span(el, &COL_SPAN), span(el, &ROW_SPAN))) {
            effect(move || {
                spans.get();
                crate::dom::with(|dom| {
                    if let Some(table) = host(dom, key).filter(|table| dom.get(*table).and_then(El::element_kind).is_some_and(|kind| std::ptr::eq(kind, <Table as Tag>::kind()))) {
                        dom.mark(table, D_STYLE);
                    }
                });
            });
        }
        el.into_node()
    })
}

/// A data cell.
pub fn td(props: ElementProps<Td>) -> Node {
    cell(props)
}

/// A header cell: bold and centred.
pub fn th(props: ElementProps<Th>) -> Node {
    cell(props)
}

macro_rules! table_children {
    ($($tag:ty),*) => {$(
        props! {
            impl ElementProps<$tag> => TABLE {
                pub fn children(self, children: impl View) -> Self {
                    self.eager_children(children)
                }
            }
        }
    )*};
}

table_children!(Table, Caption, Thead, Tbody, Tfoot, Tr, Td, Th);

macro_rules! cells {
    ($($tag:ty),*) => {$(
        props! {
            impl ElementProps<$tag> => CELL {
                /// How many columns it spans.
                pub fn colSpan(self, span: impl IntoProp<Prop<f64>>) -> Self {
                    self.element().attr_marking(&COL_SPAN, span.into_prop(), D_STYLE);
                    self
                }

                /// How many rows it spans.
                pub fn rowSpan(self, span: impl IntoProp<Prop<f64>>) -> Self {
                    self.element().attr_marking(&ROW_SPAN, span.into_prop(), D_STYLE);
                    self
                }
            }
        }
    )*};
}

cells!(Td, Th);

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::json;

    #[test]
    fn a_table_is_a_grid_as_wide_as_its_widest_row() {
        let mut app = Headless::new(
            || {
                view! {
                    <table id="t">
                        <thead><tr><th>"Name"</th><th colSpan={2}>"Age"</th></tr></thead>
                        <tbody><tr style={{ background: "#eeeeee" }}><td>"Ann"</td><td rowSpan={2}>"31"</td><td>"x"</td></tr><tr><td>"Bo"</td><td>"y"</td></tr></tbody>
                    </table>
                }
            },
            None,
        );
        let grid = app.node("t").unwrap();
        assert_eq!(grid.style.to_json().get("columns"), Some(&json!("repeat(3, auto)")));
        assert_eq!(grid.extra().control.as_ref().map(|control| (control.role.as_str(), control.label.as_str())), Some(("grid", "Table")));
        assert_eq!(grid.children.len(), 7, "the rows and row groups hold no nodes");
        let [name, age, ann, age31, ..] = &grid.children[..] else { panic!("cells: {grid:?}") };
        assert_eq!(age.style.to_json().get("gridColumn"), Some(&json!("span 2")));
        assert_eq!(age31.style.to_json().get("gridRow"), Some(&json!("span 2")));
        assert_eq!(ann.style.to_json().get("background"), Some(&json!("#eeeeee")));
        let header = &name.children[0];
        assert_eq!((header.text.as_str(), header.style.to_json().get("fontWeight"), header.style.to_json().get("textAlign")), ("Name", Some(&json!(700)), Some(&json!("center"))));
        assert_eq!(ann.children[0].style.to_json().get("textAlign"), Some(&json!("start")));
    }

    #[test]
    fn a_caption_names_the_grid_and_text_in_the_table_stands_before_it() {
        let mut app = Headless::new(|| view! { <table id="t">"loose"<caption>"People"</caption><tr><td>"a"</td></tr></table> }, None);
        let column = app.id_at(&[0]).unwrap();
        let column = app.node(&column).unwrap();
        let [before, captioned] = &column.children[..] else { panic!("{column:?}") };
        assert_eq!(before.text, "loose");
        let [caption, grid] = &captioned.children[..] else { panic!("{captioned:?}") };
        assert_eq!(caption.text, "People");
        assert_eq!(grid.extra().control.as_ref().map(|control| control.label.as_str()), Some("People"));
    }
    #[test]
    fn rows_and_cells_regions_add_remove_and_move_lay_out_as_a_fresh_render() {
        use crate::elements::html_global::follows;
        follows(
            vec![1, 2],
            vec![2, 3, 1],
            |rows| {
                view! {
                    <table><thead><tr><th>"h"</th></tr></thead><tbody>
                        <For each={move || rows.get()} key={|row: &i32| *row}>{|row: i32| view! { <tr style={{ background: "#eeeeee" }}><td>{row}</td></tr> }}</For>
                    </tbody></table>
                }
            },
            || {
                view! {
                    <table><thead><tr><th>"h"</th></tr></thead><tbody>
                        <tr style={{ background: "#eeeeee" }}><td>"2"</td></tr><tr style={{ background: "#eeeeee" }}><td>"3"</td></tr><tr style={{ background: "#eeeeee" }}><td>"1"</td></tr>
                    </tbody></table>
                }
            },
        );
        follows(
            false,
            true,
            |wide| view! { <table><tr><td rowSpan={2}>"a"</td></tr><Show when={move || wide.get()}><tr inert><td colSpan={3}>"wide"</td></tr></Show></table> },
            || view! { <table><tr><td rowSpan={2}>"a"</td></tr><tr inert><td colSpan={3}>"wide"</td></tr></table> },
        );
        follows(
            1,
            3,
            |count| view! { <table><thead><tr>{move || (0..count.get()).map(|n| view! { <td>{n}</td> }).collect::<Vec<_>>()}</tr></thead></table> },
            || view! { <table><thead><tr><td>"0"</td><td>"1"</td><td>"2"</td></tr></thead></table> },
        );
        // Sections in fragments, a region choosing them: TSX throws on a fragment among a table's
        // children (the reactive table's `table children in Fragments`), Rust lays them out.
        follows(
            false,
            true,
            |moved| {
                view! {
                    <table><tbody key={1}><tr><td>"1"</td></tr></tbody><>{move || moved.get()
                        ? <><tbody key={3}><tr><td>"3"</td></tr></tbody><tbody key={4}><tr><td>"4"</td></tr></tbody><tbody key={2}><tr><td>"2"</td></tr></tbody></>
                        : <><tbody key={2}><tr><td>"2"</td></tr></tbody><tbody key={3}><tr><td>"3"</td></tr></tbody></>}</><tbody key={5}><tr><td>"5"</td></tr></tbody></table>
                }
            },
            || {
                view! {
                    <table><tbody><tr><td>"1"</td></tr></tbody><tbody><tr><td>"3"</td></tr></tbody><tbody><tr><td>"4"</td></tr></tbody><tbody><tr><td>"2"</td></tr></tbody><tbody><tr><td>"5"</td></tr></tbody></table>
                }
            },
        );
    }

    #[test]
    fn a_row_added_to_a_long_table_sends_only_its_cells_and_what_it_changes() {
        use crate::elements::html_global::sent;
        let slot = std::rc::Rc::new(std::cell::Cell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let rows = signal((0..2000).collect::<Vec<i32>>());
                handle.set(Some(rows));
                view! {
                    <table id="t"><tbody>
                        <For each={move || rows.get()} key={|row: &i32| *row}>{|row: i32| view! { <tr><td colSpan={if row > 2000 { 3.0 } else { 1.0 }}>{row}</td><td>"x"</td></tr> }}</For>
                    </tbody></table>
                }
            },
            None,
        );
        let rows = slot.get().unwrap();
        sent(&mut app);
        rows.update(|rows| rows.push(2000));
        app.advance(std::time::Duration::ZERO);
        assert_eq!(sent(&mut app), (2, Vec::new(), 1, 0), "its two cells, and the grid's children");
        rows.update(|rows| rows.push(2001));
        app.advance(std::time::Duration::ZERO);
        let (creates, texts, children, removes) = sent(&mut app);
        assert_eq!((creates, children, removes), (2, 1, 0));
        assert_eq!(texts.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["t"], "the grid, its columns now four");
        assert_eq!(app.node("t").unwrap().style.to_json().get("columns"), Some(&json!("repeat(4, auto)")));
    }

    #[test]
    fn moved_rows_keep_their_cells() {
        use tarve_native::host::{Command, TreeMutation};
        let slot = std::rc::Rc::new(std::cell::Cell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let rows = signal(vec![1, 2, 3]);
                handle.set(Some(rows));
                view! { <table id="t"><For each={move || rows.get()} key={|row: &i32| *row}>{|row: i32| view! { <tr><td>{row}</td></tr> }}</For></table> }
            },
            None,
        );
        let cells = |app: &mut Headless| app.node("t").unwrap().children.iter().map(|cell| cell.id.clone()).collect::<Vec<_>>();
        let before = cells(&mut app);
        slot.get().unwrap().set(vec![3, 1, 2]);
        app.advance(std::time::Duration::ZERO);
        let created = app.commands().iter().any(|command| {
            matches!(command, Command::Mutate { mutations } if mutations.iter().any(|mutation| matches!(mutation, TreeMutation::Create { .. })))
        });
        assert!(!created, "no cell is built again");
        assert_eq!(cells(&mut app), [before[2].clone(), before[0].clone(), before[1].clone()]);
    }

    #[test]
    fn row_and_table_props_and_spans_follow_signals() {
        use crate::elements::html_global::follows;
        follows(false, true, |inert| view! { <table><tr inert={move || inert.get()}><td>"a"</td></tr></table> }, || view! { <table><tr inert><td>"a"</td></tr></table> });
        follows(false, true, |inert| view! { <table inert={move || inert.get()}><tr><td>"a"</td></tr></table> }, || view! { <table inert><tr><td>"a"</td></tr></table> });
        follows(
            "#ffffff",
            "#ff0000",
            |color| view! { <table><tbody><tr style={{ background: move || color.get() }}><td>"a"</td></tr></tbody></table> },
            || view! { <table><tbody><tr style={{ background: "#ff0000" }}><td>"a"</td></tr></tbody></table> },
        );
        follows(1.0, 3.0, |span| view! { <table><tr><td colSpan={move || span.get()}>"a"</td></tr></table> }, || view! { <table><tr><td colSpan={3}>"a"</td></tr></table> });
    }

    #[test]
    fn a_captions_reactive_class_and_style_show_nowhere() {
        use crate::elements::html_global::follows;
        follows(
            1,
            3,
            |count| view! { <table><caption>{move || (0..count.get()).map(|n| n.to_string()).collect::<String>()}</caption><tr><td>"a"</td></tr></table> },
            || view! { <table><caption>"012"</caption><tr><td>"a"</td></tr></table> },
        );
        follows(
            String::from("p-2"),
            String::from("p-2 md:p-4"),
            |class| view! { <table><caption class={move || class.get()}>"C"</caption><tr><td>"a"</td></tr></table> },
            || view! { <table><caption class="p-2 md:p-4">"C"</caption><tr><td>"a"</td></tr></table> },
        );
        follows(
            false,
            true,
            |inert| view! { <table><caption inert={move || inert.get()} style={{ padding: 4 }}>"C"</caption><tr><td>"a"</td></tr></table> },
            || view! { <table><caption inert style={{ padding: 4 }}>"C"</caption><tr><td>"a"</td></tr></table> },
        );
    }

    #[test]
    fn overflow_that_scrolls_makes_its_column_its_scroll_area() {
        let clicks = std::rc::Rc::new(std::cell::Cell::new(0));
        let seen = clicks.clone();
        let node = create_ref();
        let mut app = Headless::new(
            move || {
                view! {
                    <table id="t" ref={node} role="table" ariaLabel="Prices" inert onClick={move |_| seen.set(seen.get() + 1)}
                        style={{ overflowX: "auto", padding: 6, height: 50, margin: 3, color: "#ff0000" }}>
                        "lost"<caption>"Cap"</caption><thead><tr><th>"h"</th></tr></thead><tbody><tr><td>"a"</td></tr></tbody>
                    </table>
                }
            },
            None,
        );
        let outer = serde_json::to_value(app.node("t").unwrap()).unwrap();
        assert_eq!((&outer["kind"], &outer["scrollOrientation"], &outer["inert"]), (&json!("scroll"), &json!("horizontal"), &json!(true)));
        assert_eq!((&outer["aria"]["role"], &outer["aria"]["label"]), (&json!("table"), &json!("Prices")));
        assert_eq!((&outer["style"]["padding"], &outer["style"]["height"], &outer["style"]["margin"]), (&json!(6), &json!(50), &json!(3)));
        assert!(outer["style"]["foreground"].is_null());
        let column = &outer["children"][0];
        assert_eq!((&column["kind"], &column["style"]["align"], &column["style"]["margin"]), (&json!("column"), &json!("start"), &json!(0)));
        assert_eq!(column["children"][0]["text"], "lost");
        let grid = &column["children"][1]["children"][1];
        assert_eq!((&grid["id"], &grid["style"]["padding"], &grid["style"]["foreground"]), (&json!("t-content"), &json!(0), &json!("#ff0000")));
        assert_eq!(grid["control"]["label"], "Cap");
        assert!(grid["aria"]["role"].is_null() && grid["inert"] != json!(true));
        app.fire(&[0], "onClick", &[]).unwrap();
        assert_eq!(clicks.get(), 1, "its handlers are its scroll area's");
        assert_eq!(node.get().and_then(|handle| handle.id()).as_deref(), Some("t"), "its ref reaches its scroll area");
    }

    #[test]
    fn its_scroll_area_follows_signals_as_a_fresh_render_shows_it() {
        use crate::elements::html_global::follows;
        follows(
            String::new(),
            String::from("overflow-x-auto p-2"),
            |class| view! { <table id="t" class={move || class.get()}>"lost"<caption>"Cap"</caption><tr><td>"a"</td></tr></table> },
            || view! { <table id="t" class="overflow-x-auto p-2">"lost"<caption>"Cap"</caption><tr><td>"a"</td></tr></table> },
        );
        follows(
            String::from("overflow-auto"),
            String::new(),
            |class| view! { <table class={move || class.get()}><tr><td>"a"</td></tr></table> },
            || view! { <table><tr><td>"a"</td></tr></table> },
        );
        follows(
            "auto",
            "hidden",
            |y| view! { <table style={{ overflowX: "auto", overflowY: move || y.get(), padding: 4 }}><tr><td>"a"</td></tr></table> },
            || view! { <table style={{ overflowX: "auto", overflowY: "hidden", padding: 4 }}><tr><td>"a"</td></tr></table> },
        );
        follows(
            vec![1],
            vec![1, 2],
            |rows| {
                view! {
                    <table style={{ overflow: "auto" }}><tbody>
                        <For each={move || rows.get()} key={|row: &i32| *row}>{|row: i32| view! { <tr><td>{row}</td></tr> }}</For>
                    </tbody></table>
                }
            },
            || view! { <table style={{ overflow: "auto" }}><tbody><tr><td>"1"</td></tr><tr><td>"2"</td></tr></tbody></table> },
        );
        let id = signal(String::from("a"));
        let scrolls = signal(true);
        let mut app = Headless::new(
            move || view! { <table id={move || id.get()} class={move || if scrolls.get() { "overflow-auto" } else { "" }}><tr><td>"x"</td></tr></table> },
            None,
        );
        id.set(String::from("b"));
        app.advance(std::time::Duration::ZERO);
        assert_eq!(app.node("b").map(|node| node.kind_name().to_string()).as_deref(), Some("scroll"));
        assert!(app.node("b-content").is_some() && app.node("a").is_none() && app.node("a-content").is_none());
        scrolls.set(false);
        app.advance(std::time::Duration::ZERO);
        assert_eq!(app.node("b").map(|node| node.kind_name().to_string()).as_deref(), Some("view"));
        assert!(app.node("b-content").is_none());
    }
}