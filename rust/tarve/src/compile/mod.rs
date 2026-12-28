//! Elements into native nodes, by the rules of packages/core/src/reconciler.ts (and its Go port
//! go/tarve/compile.go): the focus ring of controls, variants folded, theme tokens resolved, the
//! inherited font written in, a text's runs laid out.
//!
//! Differs from TSX: `first`, `last`, `odd` and `even` fold by the element's place among its
//! parent's element children whatever it compiles to, as Chrome's `:first-child` and `:nth-child`
//! match; TSX drops that place for an HTML element it expands and a component that is no template
//! (reconciler.ts `visit`, `visitComponent`), so there they never apply.
mod flush;
pub(crate) mod font;
pub(crate) mod site;
#[cfg(test)]
mod tests;
pub(crate) mod text;

pub(crate) use flush::flush;
pub(crate) use font::Font;
pub(crate) use text::{Runs, inline_control};

use crate::dom::kind::{Content, FontClass, Kind};
use crate::dom::{
    BOUND, CONTROL_TAG, Compiled, Dom, El, ElKind, INLINE, Item, Key, LIVE, RICH, USES_POSITION,
    USES_VIEWPORT, resolved,
};
use crate::elements::attrs::INERT;
use crate::elements::{AttrValue, CONTROL, ControlProps};
use crate::event as on;
use crate::style::{self, Style, StyleKey, StyleValue, native_style, tokens};
use std::rc::Rc;
use tarve_native::host::{Control, Node as NativeNode, NodeStyle, pointer_handlers};
use tarve_style::classes::{Position, VariantContext, fold_variants};
use tarve_style::host::{InlineParent, inline_level};
use tarve_style::{HostKey, Shared, Sides};
use text::{INLINE_CONTROLS, INLINE_OBJECT, Piece, Run, RunId};

/// Kinds a `<Window>`'s focus ring also styles (the ring of a scroll area focus rests on).
const WINDOW: &str = "window";
/// The native kinds a control's focus ring goes on (reconciler.ts `interactiveKinds`): not a Label
/// that resolved to a view.
const INTERACTIVE: [&str; 6] = [
    "button",
    "input",
    "textarea",
    "pressable",
    "slider",
    "splitter",
];

/// One element's own node, compiled.
pub(crate) struct Own {
    pub node: NativeNode,
    pub font: Rc<Font>,
    pub native: &'static str,
    pub content: Content,
    pub uses: u8,
    /// Its runs as laid out, before they are JSON (in `node`).
    pub runs: Vec<Run>,
    /// A text's controls: its native children, laid out in its lines.
    pub objects: Vec<Key>,
    /// The finished style it shares (`font::finish`), which its compiled element holds.
    pub finished: Option<font::Use>,
}

/// The element's style before resolution: its kind's defaults under its own (its classes under
/// that, its overflow keys read as its kind reads them).
pub(crate) fn raw_style(el: &El) -> Style {
    let kind = el.element_kind();
    let own = if kind.and_then(|kind| kind.bare).is_some_and(|bare| bare(el)) {
        Style::new()
    } else {
        el.own_style()
    };
    let own = match kind.and_then(|kind| kind.overflow) {
        Some(overflow) => overflow(el, own),
        None => own,
    };
    match kind.and_then(|kind| kind.defaults) {
        Some(defaults) => defaults(el).overlay(&own),
        None => own,
    }
}

/// `style` without the keys it unsets (`null`: a reactive `None`).
fn set_keys(style: Style) -> Style {
    if style
        .iter()
        .any(|(_, value)| matches!(value, StyleValue::Null))
    {
        style.filter(|_, value| !matches!(value, StyleValue::Null))
    } else {
        style
    }
}

/// A phrasing element's run style inside `base`: its own (variants folded in the text's direction)
/// over its kind's, and its `size`, `weight` and `color` over both (inline-text.ts); and whether it
/// read the window's size.
fn run_style(el: &El, base: &Style, dom: &Dom) -> (Style, bool) {
    let kind = el.element_kind().expect("an element");
    let own = Style::from_entries(
        kind.run_style
            .iter()
            .map(|(key, value)| (*key, StyleValue::from(*value))),
    );
    let context = VariantContext {
        position: None,
        viewport_width: dom.viewport.0,
        viewport_height: dom.viewport.1,
        rtl: style::text(base, StyleKey::TextDirection) == Some("rtl"),
        environment: Default::default(),
    };
    let folded = fold_variants(&raw_style(el), dom.theme, &context);
    let styled = style::resolve(&folded.style, dom.theme);
    let font = style::resolve(&crate::elements::font_props(el), dom.theme);
    let run = text::compute_run_style(
        base,
        &own.overlay(&text::pick_run(&styled)).overlay(&font),
        kind.vertical_align,
    );
    (run, folded.used_viewport)
}

/// What a text's children lay out as: its pieces, the phrasing elements among them (laid out
/// inline), its controls, and whether a run's style read the window's size.
#[derive(Default)]
struct Inline {
    pieces: Vec<Piece>,
    elements: Vec<Key>,
    objects: Vec<Key>,
    uses: u8,
}

/// A text's content laid out: its text and runs, the controls lying in it, and whether a run's
/// style read the window's size.
#[derive(Default)]
struct Laid {
    text: String,
    runs: Vec<Run>,
    objects: Vec<Key>,
    uses: u8,
}

/// What an element inside a text is to it (inline-text.ts `collect`).
enum Inside {
    /// Phrasing: a run of the text.
    Run,
    /// A control: a box among its characters.
    Object,
}

/// What `el` (of `kind`) is inside a text; anything but phrasing and controls is refused, named as
/// TSX names it: a tag by itself, a component by the native kind it built.
fn inside(dom: &Dom, el: &El, kind: &'static Kind) -> Inside {
    let text = kind.content == Content::Text && kind.native == "text";
    if text && kind.phrasing {
        return Inside::Run;
    }
    if el.flags & CONTROL_TAG != 0 {
        return Inside::Object;
    }
    let tag = kind.name.starts_with(|c: char| c.is_ascii_lowercase());
    if text && !tag {
        return Inside::Run;
    }
    let name = if tag {
        kind.name
    } else {
        resolved(dom, el, kind).0
    };
    if !tag && INLINE_CONTROLS.contains(&name) {
        return Inside::Object;
    }
    panic!(
        "<{name}> cannot be inside text; only phrasing elements (span, strong, em, a, code, br, input, button…) can."
    );
}

impl Inline {
    /// Collects the pieces of `key`'s text inside `base`, runs named `id`.
    fn collect(&mut self, dom: &Dom, key: Key, base: &Rc<Style>, id: Option<&RunId>) {
        let Some(el) = dom.get(key) else {
            return;
        };
        for &child in &el.children {
            let Some(child_el) = dom.get(child) else {
                continue;
            };
            match child_el.kind {
                ElKind::Text => self.pieces.push(Piece {
                    text: child_el.text.to_string(),
                    style: base.clone(),
                    id: id.cloned(),
                    br: false,
                }),
                ElKind::Fragment(_) => self.collect(dom, child, base, id),
                ElKind::Element(kind) => {
                    if kind.name == "br" {
                        self.pieces.push(Piece {
                            text: String::new(),
                            style: base.clone(),
                            id: id.cloned(),
                            br: true,
                        });
                        self.elements.push(child);
                        continue;
                    }
                    match inside(dom, child_el, kind) {
                        Inside::Run => {
                            self.elements.push(child);
                            self.run(dom, child_el, child, base, id, false);
                        }
                        Inside::Object => {
                            self.objects.push(child);
                            self.pieces.push(Piece {
                                text: INLINE_OBJECT.to_string(),
                                style: base.clone(),
                                id: id.cloned(),
                                br: false,
                            });
                        }
                    }
                }
            }
        }
    }

    /// The pieces of phrasing element `key`, a run inside `base` (named by it when it takes clicks;
    /// `own`: the text it is in is its own node, an anonymous text).
    fn run(&mut self, dom: &Dom, el: &El, key: Key, base: &Style, id: Option<&RunId>, own: bool) {
        let (style, used_viewport) = run_style(el, base, dom);
        if used_viewport {
            self.uses |= style::USES_VIEWPORT;
        }
        let clicked = el.has_handler(on::ON_CLICK.name).then(|| RunId {
            key: dom.id_key(key),
            app: el.app_id().cloned(),
            own,
        });
        self.collect(dom, key, &Rc::new(style), clicked.as_ref().or(id));
    }

    /// The text and runs laid out under `white_space` (`style` the text's own), the phrasing
    /// elements flagged inline.
    fn lay_out(self, dom: &mut Dom, white_space: &str, style: &Style) -> Laid {
        for &child in &self.elements {
            if let Some(el) = dom.get_mut(child) {
                el.flags |= INLINE;
            }
        }
        let (text, runs) = text::layout_pieces(&self.pieces, white_space, style);
        Laid {
            text,
            runs,
            objects: self.objects,
            uses: self.uses,
        }
    }
}

/// A phrasing element outside a text: an anonymous text holding it as its one run, with only its
/// id (reconciler/intrinsics.ts `Text({ id, children: element })`).
fn anonymous_text(dom: &mut Dom, key: Key, font: &Rc<Font>) -> Own {
    let mut style = Style::new();
    let own_font = font::finish_style(&mut style, font, FontClass::Inherit, dom.theme);
    let mut inline = Inline::default();
    let mut inert = false;
    if let Some(el) = dom.get(key) {
        inline.run(dom, el, key, &style, None, true);
        inert = el.attr(INERT.name).is_some_and(AttrValue::as_bool);
    }
    let Laid {
        text,
        runs,
        objects,
        uses,
    } = inline.lay_out(
        dom,
        style::text(&style, StyleKey::WhiteSpace).unwrap_or("normal"),
        &style,
    );
    dom.set_labelled(key, false);
    let mut node = NativeNode::blank(dom.wire_id(key), "text", NodeStyle::default());
    // `inert` is global: the text the element is the anonymous box of takes it (reconciler.ts).
    node.inert = inert;
    node.text = text;
    if !runs.is_empty() {
        node.extra_mut().runs = Some(text::native_runs(&runs));
    }
    node.style = native_style(&style);
    Own {
        node,
        font: own_font,
        native: "text",
        content: Content::Text,
        uses,
        runs,
        objects,
        finished: None,
    }
}

/// Whether every child of `key` (through fragments) is plain text.
fn plain_text(dom: &Dom, key: Key, out: &mut String) -> bool {
    let Some(el) = dom.get(key) else {
        return true;
    };
    for &child in &el.children {
        let Some(child_el) = dom.get(child) else {
            continue;
        };
        match child_el.kind {
            ElKind::Text => out.push_str(&child_el.text),
            ElKind::Fragment(_) => {
                if !plain_text(dom, child, out) {
                    return false;
                }
            }
            ElKind::Element(_) => return false,
        }
    }
    true
}

/// A text node's content from `key`'s children.
fn text_content(dom: &mut Dom, key: Key, native: &str, style: &Style) -> Laid {
    let white_space = style::text(style, StyleKey::WhiteSpace).unwrap_or("normal");
    let mut plain = String::new();
    if plain_text(dom, key, &mut plain) {
        // A button's label is its text as written (reconciler.ts `textContent`).
        if native != "text" {
            return Laid {
                text: plain,
                ..Laid::default()
            };
        }
        if let Some(text) = text::layout_plain(
            &plain,
            white_space,
            style::text(style, StyleKey::TextTransform),
        ) {
            return Laid {
                text,
                ..Laid::default()
            };
        }
    }
    let mut inline = Inline::default();
    inline.collect(dom, key, &Rc::new(style.clone()), None);
    inline.lay_out(dom, white_space, style)
}

/// The runs of a text area's rich text over its value (reconciler.ts `richText`), always laid out
/// `pre-wrap`; none while it is plain text. A control in it takes its place, never a node (TSX
/// compiles none there).
fn rich_runs(dom: &mut Dom, key: Key, style: &Style) -> (Vec<Run>, u8) {
    if plain_text(dom, key, &mut String::new()) {
        return (Vec::new(), 0);
    }
    let mut inline = Inline::default();
    inline.collect(dom, key, &Rc::new(style.clone()), None);
    let Laid { runs, uses, .. } = inline.lay_out(dom, "pre-wrap", style);
    (runs, uses)
}

/// What a fresh compile read besides what `site` compares: its resolved style, and whether it
/// read its parent (an inline-level box).
pub(crate) struct Fresh {
    pub style: Style,
    pub context: bool,
}

impl Fresh {
    pub(crate) const fn new() -> Self {
        Self {
            style: Style::new(),
            context: false,
        }
    }
}

/// Compiles `key`'s own node (its children aside), with `font` from its parent and `position`
/// among its parent's element children.
pub(crate) fn compile_own(
    dom: &mut Dom,
    key: Key,
    font: &Rc<Font>,
    position: Option<(usize, usize)>,
) -> Option<Own> {
    // An element no site names compiles as it did before sites, its node built in place.
    if dom.site(key) == 0 {
        return compile_fresh(dom, key, font, position, None);
    }
    site::compile(dom, key, font, position)
}

/// `compile_own` from the element alone; what else it read goes to `fresh` when asked.
fn compile_fresh(
    dom: &mut Dom,
    key: Key,
    font: &Rc<Font>,
    position: Option<(usize, usize)>,
    fresh: Option<&mut Fresh>,
) -> Option<Own> {
    dom.compiled += 1;
    crate::elements::scroll_area::settle(dom, key);
    let el = dom.get(key)?;
    let kind = el.element_kind()?;
    if kind.anonymous {
        if let Some(fresh) = fresh {
            fresh.context = true;
        }
        return Some(anonymous_text(dom, key, font));
    }
    let rich = el.flags & RICH != 0;
    let (native, content) = match &el.compiled {
        Some(compiled) => (compiled.native, compiled.content),
        None => resolved(dom, el, kind),
    };
    // A prop its kind reads chose another native kind (TSX sends the node anew): native patches no
    // node into another kind, so the window's tree goes whole (`Dom::replace_root`).
    let kind_changed = kind.resolve.is_some()
        && el.compiled.is_some()
        && resolved(dom, el, kind) != (native, content);
    let mut raw = raw_style(el);
    if kind.flex_row
        && style::text(&raw, StyleKey::Display) == Some("flex")
        && !raw.contains(StyleKey::Direction)
    {
        raw.set(StyleKey::Direction, "row");
    }
    let (mut focusable, mut otp_slot) = (true, false);
    for (def, value) in el.attrs() {
        if def.name == "focusable" {
            focusable = value.as_bool();
        } else if std::ptr::eq(*def, &CONTROL) {
            otp_slot = value
                .get::<ControlProps>()
                .is_some_and(|control| control.role == "otpSlot");
        }
    }
    if (kind.interactive && focusable && INTERACTIVE.contains(&native))
        || otp_slot
        || native == WINDOW
    {
        let ring = style::focus_ring(&dom.theme_ring, &raw);
        if otp_slot {
            // A slot mirrors a hidden input's caret, which pointer focus moves without
            // focus-visible: its plain focus shows the ring too, under its own focus style.
            let focus = match raw.get(StyleKey::Focus) {
                Some(StyleValue::Style(focus)) => ring.overlay(focus),
                _ => ring.clone(),
            };
            raw.set(StyleKey::Focus, focus);
        }
        raw.set(StyleKey::FocusVisible, ring);
    }
    let context = VariantContext {
        position: position.map(|(index, count)| Position { index, count }),
        viewport_width: dom.viewport.0,
        viewport_height: dom.viewport.1,
        rtl: font.text(StyleKey::TextDirection) == Some("rtl"),
        environment: Default::default(),
    };
    let folded = fold_variants(&raw, dom.theme, &context);
    let mut uses = if folded.used_position {
        style::USES_POSITION
    } else {
        0
    } | if folded.used_viewport {
        style::USES_VIEWPORT
    } else {
        0
    };
    let mut read_parent = false;
    let placed = match folded.style.get_host(HostKey::Inline) {
        Some(_) => {
            read_parent = true;
            // An inline-level box as its parent lays it out (tarve_style::host's step 3).
            let parent = el
                .parent
                .and_then(|parent| dom.nearest_element(parent))
                .and_then(|parent| dom.get(parent));
            let display = parent.map(raw_style);
            let parent = parent.map(|parent| InlineParent {
                text_container: parent
                    .element_kind()
                    .is_some_and(|kind| kind.content == Content::Text),
                display: display
                    .as_ref()
                    .and_then(|style| style::text(style, StyleKey::Display)),
                text_align: font.text(StyleKey::TextAlign),
                rtl: context.rtl,
            });
            inline_level(&folded.style, parent.as_ref())
        }
        None => folded.style,
    };
    let prepared = match kind.prepare {
        Some(prepare) => prepare(dom, el, placed),
        None => placed,
    };
    let (resolved, seen) = style::resolve_seen(&prepared, dom.theme);
    let at = resolved.as_ptr();
    let style = set_keys(resolved);
    // A binding compiles it again: its style, and what its font passes on, are a frame's, not kept.
    let again = el.flags & BOUND != 0 && el.compiled.is_some();
    let reuse = seen && style.as_ptr() == at && !again && !font.of_frame();
    let font::Finish {
        style,
        font: mut own_font,
        entry,
    } = font::finish(style, font, FontClass::of(native), dom.theme, reuse);
    let mut style = style;
    if let Some(em) = kind.ua_margin
        && !style.contains(StyleKey::Margin)
    {
        let size = style
            .get(StyleKey::FontSize)
            .and_then(StyleValue::as_f64)
            .or_else(|| font.get(StyleKey::FontSize).and_then(StyleValue::as_f64))
            .unwrap_or(tokens::FONT_SIZE);
        let vertical = (em * size * 100.0).round() / 100.0;
        let inline = Some(kind.ua_inline.into());
        let margin = Sides {
            top: Some(vertical.into()),
            right: inline.clone(),
            bottom: Some(vertical.into()),
            left: inline,
        };
        style.set(StyleKey::Margin, StyleValue::Sides(Shared::new(margin)));
    }
    let mut node = NativeNode::blank(dom.wire_id(key), native, NodeStyle::default());
    for (def, value) in el.attrs() {
        (def.apply)(value, &mut node);
    }
    handler_flags(el, native, &mut node);
    crate::elements::roving_group(dom, key, &mut node);
    if let Some(finish) = kind.finish {
        finish(dom, el, &mut node, &mut style);
    }
    let composed = kind.composed && native == "pressable";
    if composed {
        let label = accessible_label(dom, key);
        let control = node.extra_mut().control.get_or_insert_with(|| {
            Box::new(Control {
                role: "button".into(),
                max: 100.0,
                step: 1.0,
                ..Control::default()
            })
        });
        if control.label.is_empty() {
            control.label = label;
        }
        let disabled = el.attr("disabled").is_some_and(|value| value.as_bool());
        if let Some(ink) = composed_ink(&style, disabled)
            && own_font.get(StyleKey::Foreground) != Some(&ink)
        {
            own_font = Rc::new(own_font.with(StyleKey::Foreground, ink));
        }
    }
    dom.set_labelled(key, composed || kind.text_label);
    if kind_changed {
        dom.replace_for(key);
    }
    let (mut runs, mut objects) = (Vec::new(), Vec::new());
    if content == Content::Text {
        let laid = text_content(dom, key, native, &style);
        uses |= laid.uses;
        node.text = laid.text;
        runs = laid.runs;
        // Only a native text holds controls; any other takes their places in its text alone.
        if native == "text" {
            objects = laid.objects;
        }
    } else if rich {
        let (laid, runs_use) = rich_runs(dom, key, &style);
        uses |= runs_use;
        runs = laid;
    }
    if !runs.is_empty() {
        node.extra_mut().runs = Some(text::native_runs(&runs));
    }
    node.style = font::node_style(entry.as_ref(), &style);
    // TSX's `reportSize` on the root (`Dom::root_reports_size`).
    if dom.root == Some(key) {
        dom.root_viewport = dom.root_reports_size();
        node.report_size |= dom.root_viewport;
    }
    if let Some(fresh) = fresh {
        *fresh = Fresh {
            style,
            context: read_parent,
        };
    }
    if (again || font.of_frame()) && !Rc::ptr_eq(&own_font, font) {
        font::frame(&own_font);
    }
    Some(Own {
        node,
        font: own_font,
        native,
        content,
        uses,
        runs,
        objects,
        finished: entry,
    })
}

/// The node flags its handlers turn on (reconciler.ts, handlers.ts `markEventFlags`): native
/// sends those events only to nodes with them.
fn handler_flags(el: &crate::dom::El, native: &str, node: &mut NativeNode) {
    if el.handlers().is_empty() {
        return;
    }
    let has = |handler: &str| el.has_handler(handler);
    let field = native == "input" || native == "textarea";
    if el.attr("dropTarget").is_none()
        && (has(on::ON_DROP.name) || has(on::ON_DRAG_ENTER.name) || has(on::ON_DRAG_LEAVE.name))
    {
        node.drop_target = true;
    }
    if el.attr("fileDropTarget").is_none()
        && (has(on::ON_FILE_DROP.name)
            || has(on::ON_FILE_DRAG_ENTER.name)
            || has(on::ON_FILE_DRAG_LEAVE.name))
    {
        node.file_drop_target = true;
    }
    node.report_size |= has(on::ON_SIZE.name);
    node.long_press |= has(on::ON_LONG_PRESS.name);
    node.pinch |= has(on::ON_PINCH.name);
    node.report_pointer |= has(on::ON_POINTER_MOVE.name) || has(on::ON_POINTER_LEAVE.name);
    let press = has(on::ON_POINTER_DOWN.name)
        || has(on::ON_POINTER_UP.name)
        || has(on::ON_POINTER_CANCEL.name);
    let bits = if press { pointer_handlers::PRESS } else { 0 }
        | if has(on::ON_DOUBLE_CLICK.name) {
            pointer_handlers::DOUBLE_CLICK
        } else {
            0
        }
        | if has(on::ON_WHEEL.name) {
            pointer_handlers::WHEEL
        } else {
            0
        }
        | if has(on::ON_CONTEXT_MENU.name) {
            pointer_handlers::CONTEXT_MENU
        } else {
            0
        };
    if bits != 0 {
        node.pointer_handlers = bits;
    }
    node.report_focus_within |= has(on::ON_FOCUS_ENTER.name) || has(on::ON_FOCUS_LEAVE.name);
    if has(on::ON_KEY_DOWN.name) && (field || node.focus_target) {
        node.report_keys = true;
    }
    if native == WINDOW && has(on::ON_CLOSE_REQUEST.name) {
        node.close_intercept = true;
    }
    let selection = field && has(on::ON_SELECTION_CHANGE.name);
    let paste = field && has(on::ON_PASTE_TEXT.name);
    let load = native == "image" && has(on::ON_IMAGE_LOAD.name);
    let type_ahead = has(on::ON_TYPE_AHEAD.name);
    let data = has(on::ON_DATA_DRAG_ENTER.name)
        || has(on::ON_DATA_DRAG_OVER.name)
        || has(on::ON_DATA_DRAG_LEAVE.name)
        || has(on::ON_DATA_DROP.name);
    if selection || paste || load || type_ahead || data {
        let extra = node.extra_mut();
        extra.text_hints.report_selection |= selection;
        extra.text_hints.report_paste |= paste;
        extra.report_load |= load;
        extra.report_type_ahead |= type_ahead;
        extra.data_drop_target |= data;
    }
}

/// The label of a composed button: the text under it, spaced and trimmed (button.ts
/// `accessibleLabel`).
fn accessible_label(dom: &Dom, key: Key) -> String {
    let mut joined = String::new();
    if let Some(el) = dom.get(key) {
        for &child in &el.children {
            dom.walk(child, &mut |_, el| {
                if el.is_text() {
                    joined.push(' ');
                    joined.push_str(&el.text);
                }
            });
        }
    }
    joined.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The ink what a composed button holds takes: its foreground (the disabled one while disabled),
/// a gradient's first stop.
fn composed_ink(style: &Style, disabled: bool) -> Option<StyleValue> {
    let disabled_ink = if disabled {
        style
            .get(StyleKey::Disabled)
            .and_then(StyleValue::as_style)
            .and_then(|state| state.get(StyleKey::Foreground))
    } else {
        None
    };
    match disabled_ink.or_else(|| style.get(StyleKey::Foreground))? {
        StyleValue::Gradient(gradient) => gradient.stops.first().map(|stop| stop.color.clone()),
        paint => Some(paint.clone()),
    }
}

/// Records what was sent for `key`'s own node; `sent_runs`: its runs, kept for the next compile to
/// compare (a flush's; a first compile keeps none).
pub(crate) fn remember(dom: &mut Dom, key: Key, own: &mut Own, sent_runs: Option<Box<Runs>>) {
    let runs = sent_runs.is_some() || !own.runs.is_empty();
    let value = own.node.extra().value.clone();
    let Some(el) = dom.get_mut(key) else {
        return;
    };
    let read_viewport = el.flags & USES_VIEWPORT != 0;
    let reads_viewport = own.uses & style::USES_VIEWPORT != 0;
    el.flags |= LIVE;
    // A node of its own: no longer a run of a text it was in before (a keyed element moved).
    el.flags &= !(USES_POSITION | USES_VIEWPORT | INLINE);
    if own.uses & style::USES_POSITION != 0 {
        el.flags |= USES_POSITION;
    }
    if reads_viewport {
        el.flags |= USES_VIEWPORT;
    }
    el.dirty = 0;
    let (children, edits) = el
        .compiled
        .take()
        .map(|compiled| {
            let (edits, _) = compiled.edits();
            (compiled.children, edits)
        })
        .unwrap_or_default();
    let mut compiled = Box::new(Compiled::new(
        own.native,
        own.content,
        own.node.style.clone(),
        &own.node.text,
        runs,
        own.font.clone(),
        children,
        own.node.focus_target,
        own.node.scroll_orientation,
        value,
        sent_runs,
    ));
    compiled.keep_edits(edits);
    if let Some(finished) = own.finished.take() {
        compiled.share(finished);
    }
    el.compiled = Some(compiled);
    match (read_viewport, reads_viewport) {
        (false, true) => dom.viewport_users += 1,
        (true, false) => dom.viewport_users -= 1,
        _ => {}
    }
}

/// An anonymous text node for a run of text pieces, named after the first.
pub(crate) fn compile_run(dom: &mut Dom, pieces: &[Key], font: &Rc<Font>) -> NativeNode {
    dom.compiled += 1;
    let mut style = Style::new();
    font::finish_style(&mut style, font, FontClass::Inherit, dom.theme);
    let mut plain = String::new();
    for &piece in pieces {
        if let Some(el) = dom.get(piece) {
            plain.push_str(&el.text);
        }
    }
    let white_space = style::text(&style, StyleKey::WhiteSpace).unwrap_or("normal");
    let transform = style::text(&style, StyleKey::TextTransform);
    let text = text::layout_plain(&plain, white_space, transform).unwrap_or_else(|| {
        let piece = Piece {
            text: plain.clone(),
            style: Rc::new(style.clone()),
            id: None,
            br: false,
        };
        text::layout_pieces(std::slice::from_ref(&piece), white_space, &style).0
    });
    let owner = pieces[0];
    let mut node = NativeNode::blank(dom.wire_id(owner), "text", native_style(&style));
    node.text = text;
    if let Some(el) = dom.get_mut(owner) {
        el.flags |= LIVE;
        el.dirty = 0;
        el.compiled = Some(Box::new(Compiled::new(
            "text",
            Content::Text,
            node.style.clone(),
            &node.text,
            false,
            font.clone(),
            Vec::new(),
            false,
            node.scroll_orientation,
            None,
            None,
        )));
    }
    node
}

/// Runs `key`'s kind's `arrange` before its children are listed.
pub(crate) fn arrange(dom: &mut Dom, key: Key) {
    if let Some(arrange) = dom
        .get(key)
        .and_then(El::element_kind)
        .and_then(|kind| kind.arrange)
    {
        arrange(dom, key);
    }
}

/// Structure a created subtree needs beyond its nested nodes: a node that moved into it keeps
/// its native node, listed by a children mutation instead of nested.
#[derive(Default)]
pub(crate) struct Moves {
    pub creates: Vec<NativeNode>,
    pub children: Vec<(String, Vec<String>)>,
}

/// Compiles `key` and everything under it into a native subtree, all of it live from now.
pub(crate) fn compile_tree(
    dom: &mut Dom,
    key: Key,
    font: &Rc<Font>,
    position: Option<(usize, usize)>,
    moves: &mut Moves,
) -> Option<NativeNode> {
    // A window's first document compiles with no flush before it.
    dom.settle_ids();
    arrange(dom, key);
    let mut own = compile_own(dom, key, font, position)?;
    remember(dom, key, &mut own, None);
    let Own {
        mut node,
        font: child_font,
        content,
        objects,
        ..
    } = own;
    // A box's children, or the controls lying in a text (no position among siblings for them).
    let (items, positioned) = match content {
        Content::Block => (dom.items(key), true),
        Content::Text if !objects.is_empty() => {
            (objects.into_iter().map(Item::Element).collect(), false)
        }
        _ => return Some(node),
    };
    let count = items
        .iter()
        .filter(|item| matches!(item, Item::Element(_)))
        .count();
    let owners: Vec<Key> = items.iter().map(Item::owner).collect();
    let mut moved = owners
        .iter()
        .any(|owner| dom.get(*owner).is_some_and(|el| el.live()));
    let listed = moves.children.len();
    let mut children = Vec::with_capacity(items.len());
    let mut index = 0;
    for item in &items {
        let child = match item {
            Item::Element(child) => {
                let at = positioned.then_some((index, count));
                index += 1;
                if dom.get(*child).is_some_and(|el| el.live()) {
                    continue;
                }
                compile_tree(dom, *child, &child_font, at, moves)
            }
            Item::Run(pieces) => {
                if dom.get(pieces[0]).is_some_and(|el| el.live()) {
                    continue;
                }
                Some(compile_run(dom, pieces, &child_font))
            }
        };
        if let Some(child) = child {
            children.push(child);
        }
    }
    // Native takes a children mutation only for a node created whole by the batch, nothing nested
    // in it (tree.rs `mutate_prevalidated`): a node below listing its children makes this one list
    // them too, up to the subtree's root.
    moved |= moves.children.len() > listed;
    if let Some(compiled) = dom.get_mut(key).and_then(|el| el.compiled.as_mut()) {
        compiled.children = owners.clone();
    }
    if moved {
        moves.children.push((
            node.id.clone(),
            owners.iter().map(|owner| dom.wire_id(*owner)).collect(),
        ));
        moves.creates.extend(children);
    } else {
        node.children = children;
    }
    // The root compiled before what it holds: whether a style under it read the window's size is
    // known now.
    if dom.root == Some(key) && dom.root_reports_size() && !dom.root_viewport {
        node.report_size = true;
        dom.root_viewport = true;
    }
    Some(node)
}

/// A window's tree compiled whole from its `root` (its first document, or a view replacing the
/// last), which nests every node: an element in it live already (a kept one, from another window
/// or the view it replaces) has its node where it was, so the tree compiles again with it made
/// anew. What the batch hands on outside it waits for the flush (`Dom::ids_aside`).
pub(crate) fn compile_root(dom: &mut Dom, root: Key) -> Option<NativeNode> {
    dom.ids_aside(root, |dom| {
        let font = Rc::new(Font::default());
        let mut moves = Moves::default();
        let native = compile_tree(dom, root, &font, None, &mut moves)?;
        if moves.creates.is_empty() && moves.children.is_empty() {
            return Some(native);
        }
        dom.unmount(root);
        compile_tree(dom, root, &font, None, &mut Moves::default())
    })
}

/// Whether a resolved style keeps every key of `old` (a node set can add and change keys, never
/// remove them).
pub(crate) fn style_changes(
    old: &NodeStyle,
    new: &NodeStyle,
) -> Option<Vec<(StyleKey, StyleValue)>> {
    if old.iter().any(|(key, _)| new.get(key).is_none()) {
        return None;
    }
    Some(
        new.iter()
            .filter(|(key, value)| old.get(*key) != Some(*value))
            .map(|(key, value)| (key, value.clone()))
            .collect(),
    )
}
