//! CSS font inheritance (packages/core/src/reconciler/fonts.ts): what a node takes from the font
//! its parent passes down, and what it passes to its children.
use crate::dom::kind::FontClass;
use crate::style::{Style, StyleKey, StyleValue, Theme, text, tokens};
use rustc_hash::{FxBuildHasher, FxHashMap};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use tarve_native::host::NodeStyle;
use tarve_style::theme::{SystemAppearance, resolve_color};

/// Font properties a node passes to its descendants, as CSS inherits them.
pub(crate) const INHERITED_FONT: [StyleKey; 17] = [
    StyleKey::FontFamily,
    StyleKey::FontStyle,
    StyleKey::LetterSpacing,
    StyleKey::WordSpacing,
    StyleKey::FontVariantNumeric,
    StyleKey::FontFeatureSettings,
    StyleKey::FontSize,
    StyleKey::FontWeight,
    StyleKey::LineHeight,
    StyleKey::Foreground,
    StyleKey::TextAlign,
    StyleKey::TextTransform,
    StyleKey::WhiteSpace,
    StyleKey::TextShadow,
    StyleKey::WordBreak,
    StyleKey::OverflowWrap,
    StyleKey::TextIndent,
];

/// Inherited values controls (buttons, inputs) take too.
const CONTROL_FONT: [StyleKey; 5] = [
    StyleKey::FontFamily,
    StyleKey::FontStyle,
    StyleKey::LetterSpacing,
    StyleKey::WordSpacing,
    StyleKey::TextTransform,
];

fn inherited(key: StyleKey) -> bool {
    INHERITED_FONT.contains(&key) || key == StyleKey::TextDirection
}

/// The inherited values a node passes down: only those some ancestor set.
#[derive(Default, Debug)]
pub(crate) struct Font {
    values: Vec<(StyleKey, StyleValue)>,
    /// Made this turn by an element a binding compiled again, or under such a font: what it passes to
    /// compiles again each frame a binding writes it, so their finished styles are not kept under it
    /// until the turn ends (`frame`).
    frame: Cell<bool>,
}

impl PartialEq for Font {
    fn eq(&self, other: &Self) -> bool {
        self.values == other.values
    }
}

impl Font {
    pub(crate) fn get(&self, key: StyleKey) -> Option<&StyleValue> {
        self.values
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| value)
    }

    /// The text of `key`'s value: its keyword, or its string.
    pub(crate) fn text(&self, key: StyleKey) -> Option<&str> {
        let value = self.get(key)?;
        value.keyword(key).or_else(|| value.as_str())
    }

    /// This font with `key` set to `value`.
    pub(crate) fn with(&self, key: StyleKey, value: StyleValue) -> Self {
        let mut font = Self {
            values: self.values.clone(),
            frame: Cell::new(false),
        };
        font.set(key, value);
        font
    }

    fn set(&mut self, key: StyleKey, value: StyleValue) {
        match self.values.iter_mut().find(|(name, _)| *name == key) {
            Some(slot) => slot.1 = value,
            None => self.values.push((key, value)),
        }
    }
}

/// The CSS initial font values: the theme's.
fn initial(key: StyleKey, theme: &Theme) -> Option<StyleValue> {
    Some(match key {
        StyleKey::FontFamily => StyleValue::from(tokens::FONT_FAMILY),
        StyleKey::FontSize => StyleValue::from(tokens::FONT_SIZE),
        StyleKey::FontWeight => StyleValue::from(400),
        StyleKey::LineHeight => StyleValue::from(tokens::LINE_HEIGHT),
        StyleKey::Foreground => StyleValue::Color(resolve_color(
            &theme.colors.foreground,
            theme,
            &SystemAppearance::default(),
        )?),
        _ => return None,
    })
}

/// The computed value of `text-align: match-parent` under a parent of `parent` and direction.
fn match_parent(parent: Option<&str>, rtl: bool) -> &str {
    match parent {
        None | Some("start") | Some("match-parent") => {
            if rtl {
                "right"
            } else {
                "left"
            }
        }
        Some("end") => {
            if rtl {
                "left"
            } else {
                "right"
            }
        }
        Some(other) => other,
    }
}

/// Writes what the node inherits into its resolved `style`, and returns the font its children
/// get (the parent's own when the node sets none of it).
pub(crate) fn finish_style(
    style: &mut Style,
    parent: &Rc<Font>,
    class: FontClass,
    theme: &Theme,
) -> Rc<Font> {
    let rtl = parent.text(StyleKey::TextDirection) == Some("rtl");
    if text(style, StyleKey::TextAlign) == Some("match-parent") {
        let align = match_parent(parent.text(StyleKey::TextAlign), rtl).to_string();
        style.set(StyleKey::TextAlign, align);
    }
    if rtl && !style.contains(StyleKey::TextDirection) {
        style.set(StyleKey::TextDirection, "rtl");
    }
    match class {
        FontClass::Inherit => {
            for key in INHERITED_FONT {
                if style.contains(key) {
                    continue;
                }
                if let Some(value) = parent.get(key).cloned().or_else(|| initial(key, theme)) {
                    style.set(key, value);
                }
            }
        }
        FontClass::Control => {
            for key in CONTROL_FONT {
                if !style.contains(key)
                    && let Some(value) = parent.get(key)
                {
                    style.set(key, value.clone());
                }
            }
            if !style.contains(StyleKey::FontFamily) {
                style.set(StyleKey::FontFamily, tokens::FONT_FAMILY);
            }
        }
        FontClass::None => {}
    }
    let mut own: Option<Font> = None;
    for (key, value) in style.iter() {
        if !inherited(key) || parent.get(key) == Some(value) {
            continue;
        }
        own.get_or_insert_with(|| Font {
            values: parent.values.clone(),
            frame: Cell::new(false),
        })
        .set(key, value.clone());
    }
    match own {
        Some(font) => Rc::new(font),
        None => parent.clone(),
    }
}

thread_local! {
    /// Fonts made this turn under a binding (`Font::frame`), told so until the turn ends.
    static FRAME_FONTS: RefCell<Vec<Rc<Font>>> = const { RefCell::new(Vec::new()) };
}

/// `font`, made this turn by an element a binding compiled again (or under such a font), passes a
/// frame's values: nothing finished under it is kept until the turn ends.
pub(crate) fn frame(font: &Rc<Font>) {
    font.frame.set(true);
    FRAME_FONTS.with(|fonts| fonts.borrow_mut().push(font.clone()));
}

impl Font {
    /// Made this turn under a binding (`frame`).
    pub(crate) fn of_frame(&self) -> bool {
        self.frame.get()
    }
}

/// Bytes of finished styles a thread keeps at most (`Finished::bytes`): past them one more is not
/// kept.
const MEMO_BYTES: usize = 256 * 1024;

/// A finished style's place in the memo: the addresses of the resolved style and the parent's font,
/// the font class.
type MemoKey = (usize, usize, u8);

/// What `finish_style` made of a resolved style under a parent's font, kept for every element
/// compiled from the same two (and font class, under the same theme): its style, the font its
/// children get and its node's style.
#[cfg_attr(
    not(any(debug_assertions, feature = "testing")),
    expect(
        dead_code,
        reason = "`resolved` and `parent` are held for their addresses; `check` alone reads them"
    )
)]
pub(crate) struct Finished {
    style: Style,
    font: Rc<Font>,
    node: NodeStyle,
    /// What it was made from, held so that no other value takes their addresses (its key).
    resolved: Style,
    parent: Rc<Font>,
    key: MemoKey,
    /// About the bytes of what it holds: each style allocation of its own, its font when it made one.
    bytes: usize,
    #[cfg(test)]
    hits: Cell<usize>,
}

/// About the bytes of `style`'s own allocation (none for a static one).
fn style_bytes(style: &Style) -> usize {
    if Style::strong_count(style) == usize::MAX {
        0
    } else {
        96 + style.len() * size_of::<StyleValue>()
    }
}

/// An element's hold on the finished style it was compiled with (`Compiled::share`): the memo keeps
/// an entry while one lives, whatever else holds its styles.
#[derive(Clone)]
pub(crate) struct Use(Rc<Finished>);

impl Use {
    /// The node style it gives.
    pub(crate) fn node(&self) -> &NodeStyle {
        &self.0.node
    }

    /// The font it gives the children.
    pub(crate) fn font(&self) -> &Rc<Font> {
        &self.0.font
    }

    /// `node` and `font` are the ones it gives.
    pub(crate) fn gives(&self, node: &NodeStyle, font: &Rc<Font>) -> bool {
        Style::ptr_eq(node, &self.0.node) && Rc::ptr_eq(font, &self.0.font)
    }
}

impl Drop for Use {
    fn drop(&mut self) {
        // The memo's handle and this one: the last element lets go, the end of the turn drops it.
        if Rc::strong_count(&self.0) == 2 {
            let key = self.0.key;
            let _ = MEMO.try_with(|memo| {
                if let Ok(mut memo) = memo.try_borrow_mut() {
                    memo.gone.push(key);
                }
            });
        }
    }
}

/// Finished styles by `MemoKey`.
struct Memo {
    entries: FxHashMap<MemoKey, Rc<Finished>>,
    /// The theme they were made under.
    theme: usize,
    bytes: usize,
    /// Entries the last element holding them let go of since the last `purge` (`Use`'s drop, also
    /// when no element took one kept).
    gone: Vec<MemoKey>,
}

impl Memo {
    const fn new() -> Self {
        Self {
            entries: FxHashMap::with_hasher(FxBuildHasher),
            theme: 0,
            bytes: 0,
            gone: Vec::new(),
        }
    }

    fn clear(&mut self, theme: usize) {
        self.entries.clear();
        self.theme = theme;
        self.bytes = 0;
        self.gone.clear();
    }
}

thread_local! {
    static MEMO: RefCell<Memo> = const { RefCell::new(Memo::new()) };
}

/// What `finish` gives: the finished style and the font the children get, and the entry they are
/// shared through.
pub(crate) struct Finish {
    pub style: Style,
    pub font: Rc<Font>,
    pub entry: Option<Use>,
}

/// `finish_style` of `resolved` under `parent`, shared with every element compiled from the same
/// (`reuse`: `resolved` is a style resolved before and held as resolved, of an element no binding
/// writes under a font no binding writes; one resolved the first time, or a binding's value, is
/// finished on its own and kept nowhere).
pub(crate) fn finish(
    resolved: Style,
    parent: &Rc<Font>,
    class: FontClass,
    theme: &'static Theme,
    reuse: bool,
) -> Finish {
    #[cfg(test)]
    let reuse = reuse && !OFF.with(Cell::get);
    if !reuse {
        let mut style = resolved;
        let font = finish_style(&mut style, parent, class, theme);
        return Finish {
            style,
            font,
            entry: None,
        };
    }
    let key = (
        resolved.as_ptr() as usize,
        Rc::as_ptr(parent) as usize,
        class as u8,
    );
    let theme_at = std::ptr::from_ref(theme) as usize;
    let found = MEMO.with(|memo| {
        let mut memo = memo.borrow_mut();
        if memo.theme != theme_at {
            memo.clear(theme_at);
        }
        if let Some(entry) = memo.entries.get(&key) {
            return Ok(entry.clone());
        }
        let mut style = resolved.clone();
        let font = finish_style(&mut style, parent, class, theme);
        let own = |other: &Style| !Style::ptr_eq(&style, other);
        let mut bytes = size_of::<Finished>() + 64 + style_bytes(&resolved);
        if own(&resolved) {
            bytes += style_bytes(&style);
        }
        if !Rc::ptr_eq(&font, parent) {
            bytes += 40 + font.values.len() * size_of::<(StyleKey, StyleValue)>();
        }
        let node = crate::style::to_native(&style);
        if own(&node) && !Style::ptr_eq(&node, &resolved) {
            bytes += style_bytes(&node);
        }
        if memo.bytes + bytes > MEMO_BYTES {
            #[cfg(test)]
            count(REFUSED);
            return Err(Finish {
                style,
                font,
                entry: None,
            });
        }
        #[cfg(test)]
        count(KEPT);
        let entry = Rc::new(Finished {
            style: style.clone(),
            font: font.clone(),
            node,
            resolved,
            parent: parent.clone(),
            key,
            bytes,
            #[cfg(test)]
            hits: Cell::new(0),
        });
        memo.bytes += bytes;
        memo.entries.insert(key, entry.clone());
        Err(Finish {
            style,
            font,
            entry: Some(Use(entry)),
        })
    });
    match found {
        Ok(entry) => {
            #[cfg(test)]
            {
                entry.hits.set(entry.hits.get() + 1);
                count(REUSED);
            }
            #[cfg(any(debug_assertions, feature = "testing"))]
            if super::site::checking() {
                check(&entry, class, theme);
            }
            Finish {
                style: entry.style.clone(),
                font: entry.font.clone(),
                entry: Some(Use(entry)),
            }
        }
        Err(finish) => finish,
    }
}

/// The node style of `style`, the finished style of `entry` or what a write after made of it.
pub(crate) fn node_style(entry: Option<&Use>, style: &Style) -> NodeStyle {
    match entry {
        Some(Use(entry)) if Style::ptr_eq(style, &entry.style) => entry.node.clone(),
        _ => crate::style::native_style(style),
    }
}

/// Drops the finished styles no element holds, of those let go since the last time: at the end of
/// a turn (nothing to look at in one that let go of none).
pub(crate) fn purge() {
    for font in FRAME_FONTS.with(|fonts| std::mem::take(&mut *fonts.borrow_mut())) {
        font.frame.set(false);
    }
    MEMO.with(|memo| {
        let mut memo = memo.borrow_mut();
        let memo = &mut *memo;
        for key in memo.gone.drain(..) {
            #[cfg(test)]
            count(LOOKED);
            if let Some(entry) = memo.entries.get(&key)
                && Rc::strong_count(entry) == 1
            {
                #[cfg(test)]
                count(DROPPED);
                memo.bytes -= entry.bytes;
                memo.entries.remove(&key);
            }
        }
    });
}

/// Every finished style goes (`Dom::reset`, an app's end).
pub(crate) fn release_all() {
    MEMO.with(|memo| memo.borrow_mut().clear(0));
    FRAME_FONTS.with(|fonts| fonts.borrow_mut().clear());
}

/// TEST: the finished styles kept on this thread, and about the bytes they hold.
#[cfg(test)]
pub(crate) fn kept() -> (usize, usize) {
    MEMO.with(|memo| {
        let memo = memo.borrow();
        (memo.entries.len(), memo.bytes)
    })
}

/// Panics unless finishing `entry`'s resolved style again gives what it kept.
#[cfg(any(debug_assertions, feature = "testing"))]
fn check(entry: &Finished, class: FontClass, theme: &Theme) {
    let mut style = entry.resolved.clone();
    let font = finish_style(&mut style, &entry.parent, class, theme);
    let node = crate::style::to_native(&style);
    assert!(
        style == entry.style && *font == *entry.font && node == entry.node,
        "tarve: a finished style kept for reuse differs from finishing it\nkept:     {:?} {:?}\nfinished: {:?} {:?}",
        entry.style,
        entry.font,
        style,
        font
    );
    CHECKED.with(|checked| checked.0.set(checked.0.get() + 1));
}

/// Finished styles `check` found equal to finishing them on this thread, told when the thread ends
/// if `TARVE_SITE_CHECK` asked for checks.
#[cfg(any(debug_assertions, feature = "testing"))]
struct Checked(Cell<usize>);

#[cfg(any(debug_assertions, feature = "testing"))]
impl Drop for Checked {
    fn drop(&mut self) {
        if self.0.get() > 0 && std::env::var_os("TARVE_SITE_CHECK").is_some() {
            eprintln!(
                "tarve style memo: {} reused finished styles checked against finishing them",
                self.0.get()
            );
        }
    }
}

#[cfg(any(debug_assertions, feature = "testing"))]
thread_local! {
    static CHECKED: Checked = const { Checked(Cell::new(0)) };
}

#[cfg(test)]
thread_local! {
    /// TEST: every style finished on its own (`finish` keeps nothing).
    static OFF: Cell<bool> = const { Cell::new(false) };
    /// TEST: finished styles kept, refused for room, reused; and of those let go, looked at and
    /// dropped by a purge (`Counts`).
    static COUNTS: Cell<[usize; 5]> = const { Cell::new([0; 5]) };
}

#[cfg(test)]
const KEPT: usize = 0;
#[cfg(test)]
const REFUSED: usize = 1;
#[cfg(test)]
const REUSED: usize = 2;
#[cfg(test)]
const LOOKED: usize = 3;
#[cfg(test)]
const DROPPED: usize = 4;

#[cfg(test)]
fn count(at: usize) {
    COUNTS.with(|counts| {
        let mut all = counts.get();
        all[at] += 1;
        counts.set(all);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dom::Element;
    use crate::dom::kind::Kind;
    use crate::prelude::*;
    use crate::testing::Headless;
    use crate::{AppHandle, OpenWindowOptions, Signal, use_app};
    use serde_json::Value;
    use tarve_native::host::Command;

    /// TEST: finished styles `check` found equal on this thread.
    fn checked() -> usize {
        CHECKED.with(|checked| checked.0.get())
    }

    /// The finished styles kept, each with the elements that reused it.
    fn entries() -> Vec<(Style, usize)> {
        MEMO.with(|memo| {
            memo.borrow()
                .entries
                .values()
                .map(|entry| (entry.style.clone(), entry.hits.get()))
                .collect()
        })
    }

    /// A document without native ids (an app's own numbering).
    fn strip(value: &mut Value) {
        match value {
            Value::Object(map) => {
                for id in ["id", "group", "rovingGroup"] {
                    map.remove(id);
                }
                map.values_mut().for_each(strip);
            }
            Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }

    /// A text whose kind writes its style once it is finished (as a finish hook may).
    static WRITES: Kind = Kind {
        finish: Some(|_, _, _, style| style.set(StyleKey::Opacity, 0.5)),
        ..Kind::text("Writes")
    };

    fn writer(id: &str) -> Node {
        let el = Element::new(&WRITES);
        el.id(Prop::Static(id.to_string()));
        el.children("w");
        el.into_node()
    }

    /// A paragraph (its user-agent margin) and a kind whose hook writes its style, finished alike
    /// with plain texts around them: they share the texts' finished style and write into copies of
    /// their own; the texts after them get it as it was.
    #[test]
    fn writes_after_finish_leave_the_shared_style() {
        // The style the texts resolve to, resolved once before (a first resolution keeps nothing).
        drop(Headless::new(|| view! { <Text>"warm"</Text> }, None));
        let mut app = Headless::new(
            || view! { <Column><Text id="a">"a"</Text><Text id="b">"b"</Text><p id="p">"para"</p>{writer("w")}<Text id="c">"c"</Text></Column> },
            None,
        );
        let style = |app: &mut Headless, id: &str| app.node(id).expect(id).style.to_json();
        for id in ["a", "b", "c"] {
            let text = style(&mut app, id);
            assert!(
                text.get("margin").is_none() && text.get("opacity").is_none(),
                "{id}: {text}"
            );
        }
        assert!(style(&mut app, "p").get("margin").is_some());
        assert_eq!(style(&mut app, "w").get("opacity"), Some(&Value::from(0.5)));
        let shared: Vec<(Style, usize)> = entries()
            .into_iter()
            .filter(|(_, hits)| *hits >= 4)
            .collect();
        assert_eq!(
            shared.len(),
            1,
            "the texts, the paragraph and the writer share one finished style"
        );
        let (style, _) = &shared[0];
        assert!(
            !style.contains(StyleKey::Margin) && !style.contains(StyleKey::Opacity),
            "{style:?}"
        );
    }

    type Signals = (Signal<bool>, Signal<f64>, Signal<String>, Signal<bool>);

    /// Texts under a font a signal sizes, a class a signal names, a direction a signal turns (each
    /// column made again, its texts compiled anew under its font), in a window whose theme a signal
    /// chooses.
    fn screen((dark, size, class, rtl): Signals) -> impl View {
        let theme = move || {
            if dark.get() {
                ThemeChoice::DARK
            } else {
                ThemeChoice::LIGHT
            }
        };
        let texts = |n: usize| {
            (0..n).map(|i| view! { <Row><Text>"a"</Text><Text style={{ color: "primary" }}>{format!("b{i}")}</Text><p>"para"</p><Button>"ok"</Button></Row> }).collect::<Vec<_>>()
        };
        view! {
            <Window title="memo" theme={theme}>
                {move || { let size = size.get(); view! { <Column style={{ fontSize: size }}>{texts(4)}</Column> } }}
                {move || { let class = class.get(); view! { <Column class={class}>{texts(3)}</Column> } }}
                {move || {
                    let direction = if rtl.get() { "rtl" } else { "ltr" };
                    view! { <Column style={{ textDirection: direction }}>{texts(3)}<Text style={{ textAlign: "match-parent" }}>"aligned"</Text></Column> }
                }}
            </Window>
        }
    }

    /// The screen's documents after each step, finished styles kept or not: built, the font
    /// resized, the class changed, the direction turned, the dark theme, the font again.
    fn steps(off: bool) -> Vec<Value> {
        OFF.with(|cell| cell.set(off));
        let slot: Rc<Cell<Option<Signals>>> = Rc::default();
        let shared = slot.clone();
        let mut app = Headless::new(
            move || {
                let signals = (
                    signal(false),
                    signal(14.0),
                    signal(String::from("text-sm")),
                    signal(false),
                );
                shared.set(Some(signals));
                screen(signals)
            },
            None,
        );
        let (dark, size, class, rtl) = slot.get().expect("the view ran");
        let mut documents = Vec::new();
        let mut step = |app: &mut Headless| {
            app.advance(std::time::Duration::ZERO);
            let mut document = app.document();
            strip(&mut document);
            documents.push(document);
        };
        step(&mut app);
        size.set(20.0);
        step(&mut app);
        class.set(String::from("text-lg font-bold"));
        step(&mut app);
        rtl.set(true);
        step(&mut app);
        dark.set(true);
        step(&mut app);
        size.set(16.0);
        step(&mut app);
        drop(app);
        OFF.with(|cell| cell.set(false));
        documents
    }

    /// Finished styles kept give what finishing gives, through a parent's font a signal changes, a
    /// class change, a direction turned and a theme change (each reuse checked against finishing).
    #[test]
    fn kept_finished_styles_are_what_finishing_gives() {
        let before = checked();
        let alone = steps(true);
        assert_eq!(checked(), before, "nothing kept, nothing reused");
        let kept = steps(false);
        assert!(checked() - before > 50, "reused {}", checked() - before);
        for (at, (alone, kept)) in alone.iter().zip(&kept).enumerate() {
            assert_eq!(alone, kept, "step {at}");
        }
    }

    /// The main window's document and a second window's, opened with the dark theme (one theme for
    /// all windows: the first compiles again under it).
    fn two_windows(off: bool) -> (Value, Value) {
        OFF.with(|cell| cell.set(off));
        let handle: Rc<RefCell<Option<AppHandle>>> = Rc::default();
        let out = handle.clone();
        let texts = || {
            (0..4).map(|i| view! { <Row><Text>"a"</Text><Text style={{ color: "primary" }}>{format!("b{i}")}</Text><Button>"ok"</Button></Row> }).collect::<Vec<_>>()
        };
        let mut app = Headless::new(
            move || {
                *out.borrow_mut() = Some(use_app());
                view! { <Column>{texts()}</Column> }
            },
            None,
        );
        app.commands();
        let handle = handle.borrow_mut().take().expect("the view ran");
        handle
            .open_window(
                move || {
                    view! { <Window theme={ThemeChoice::DARK}><Column>{texts()}</Column></Window> }
                        .into_node()
                },
                OpenWindowOptions {
                    id: Some("second".into()),
                    ..OpenWindowOptions::default()
                },
            )
            .unwrap();
        app.advance(std::time::Duration::ZERO);
        let mut second = app
            .commands()
            .into_iter()
            .find_map(|command| match command {
                Command::OpenWindow { document, .. } => serde_json::to_value(&document.root).ok(),
                _ => None,
            })
            .expect("the second window opened");
        let mut main = app.document();
        strip(&mut main);
        strip(&mut second);
        drop(app);
        OFF.with(|cell| cell.set(false));
        (main, second)
    }

    /// A second window with another theme: both windows' nodes are what finishing gives.
    #[test]
    fn a_second_window_with_another_theme_finishes_alike() {
        let before = checked();
        let alone = two_windows(true);
        let kept = two_windows(false);
        assert!(checked() > before, "reused none");
        assert_eq!(alone.0, kept.0, "the main window");
        assert_eq!(alone.1, kept.1, "the second window");
        assert_ne!(
            kept.0,
            steps_light_main(),
            "the main window took the dark theme"
        );
    }

    fn steps_light_main() -> Value {
        let mut app = Headless::new(
            || view! { <Column>{(0..4).map(|i| view! { <Row><Text>"a"</Text><Text style={{ color: "primary" }}>{format!("b{i}")}</Text><Button>"ok"</Button></Row> }).collect::<Vec<_>>()}</Column> },
            None,
        );
        let mut main = app.document();
        strip(&mut main);
        main
    }

    /// Rows whose style a binding writes each frame over a background of their own resolve a style
    /// never seen before each time: none is kept, however many frames.
    #[test]
    fn styles_a_binding_changes_each_frame_keep_nothing() {
        let slot: Rc<Cell<Option<Signal<u32>>>> = Rc::default();
        let shared = slot.clone();
        let mut app = Headless::new(
            move || {
                let frame = signal(0u32);
                shared.set(Some(frame));
                view! { <Column>{(0..300).map(|i| view! { <div style={{ width: move || 100.0 + ((frame.get() as usize + i) % 200) as f64, height: 4, background: format!("rgb({}, {}, 128)", i % 256, i / 256 % 256) }} /> }).collect::<Vec<_>>()}</Column> }
            },
            None,
        );
        let frame = slot.get().expect("the view ran");
        let (mounted, _) = kept();
        for at in 1..=40 {
            frame.set(at);
            app.advance(std::time::Duration::ZERO);
        }
        let (entries, bytes) = kept();
        assert!(
            mounted <= 3 && entries <= 3,
            "kept {mounted} once mounted, {entries} ({bytes} B) after 40 frames"
        );
    }

    fn counts() -> [usize; 5] {
        COUNTS.with(Cell::get)
    }

    fn since(before: [usize; 5]) -> [usize; 5] {
        let now = counts();
        std::array::from_fn(|at| now[at] - before[at])
    }

    /// Every entry kept is held by an element: none stays that none holds.
    fn all_held() -> bool {
        MEMO.with(|memo| {
            memo.borrow()
                .entries
                .values()
                .all(|entry| Rc::strong_count(entry) > 1)
        })
    }

    /// A screen kept finished styles while shown; once it went, the end of the turn dropped all
    /// but the two the root and its column hold, whatever the value caches and the headless host
    /// hold.
    #[test]
    fn a_screen_gone_leaves_its_finished_styles() {
        let screen = || {
            (0..20).map(|i| view! { <Row><Text>"a"</Text><Text style={{ color: "primary" }}>{format!("b{i}")}</Text><p>"para"</p><Button>"ok"</Button><div /></Row> }).collect::<Vec<_>>()
        };
        // The styles resolved once before (a first resolution keeps nothing), the column's too.
        drop(Headless::new(
            move || view! { <Column>{screen()}</Column> },
            None,
        ));
        let slot: Rc<Cell<Option<Signal<bool>>>> = Rc::default();
        let shared = slot.clone();
        let mut app = Headless::new(
            move || {
                let shown = signal(true);
                shared.set(Some(shown));
                view! { <Column>{move || shown.get().then(screen)}</Column> }
            },
            None,
        );
        app.advance(std::time::Duration::ZERO);
        let (shown_entries, shown_bytes) = kept();
        assert!(
            shown_entries > 5,
            "the screen kept finished styles: {shown_entries}"
        );
        slot.get().expect("the view ran").set(false);
        app.advance(std::time::Duration::ZERO);
        let (left, bytes) = kept();
        println!(
            "finished styles: {shown_entries} kept ({shown_bytes} B) while shown; {left} ({bytes} B) once the screen went"
        );
        assert_eq!(
            left,
            2,
            "the root's and the column's alone stay: {:?}",
            entries()
        );
        assert!(all_held());
        drop(app);
        assert_eq!(kept(), (0, 0), "an app ended keeps none");
    }

    /// Screen `screen` (none for 0): `per` rows of three views of a width of the row's own.
    fn widths(screen: usize, per: usize) -> Vec<impl View> {
        let rows = if screen == 0 { 0 } else { per };
        (0..rows)
            .map(move |i| {
                let width = (screen * 1000 + i) as f64 + 1.0;
                view! { <Row><div style={{ width: width, height: 3.0 }} /><div style={{ width: width, height: 3.0 }} /><div style={{ width: width, height: 3.0 }} /></Row> }
            })
            .collect()
    }

    fn screens(per: usize) -> (Headless, Signal<usize>) {
        let slot: Rc<Cell<Option<Signal<usize>>>> = Rc::default();
        let shared = slot.clone();
        let mut app = Headless::new(
            move || {
                let screen = signal(0);
                shared.set(Some(screen));
                view! { <Column>{move || widths(screen.get(), per)}</Column> }
            },
            None,
        );
        app.commands();
        (app, slot.get().expect("the view ran"))
    }

    fn show(app: &mut Headless, screen: Signal<usize>, number: usize) {
        screen.set(number);
        app.advance(std::time::Duration::ZERO);
        app.commands();
    }

    /// A hundred screens in turn, each of styles of its own: each leaves nothing once gone, the memo
    /// never fills, and the last keeps and reuses for its views as the first did.
    #[test]
    fn a_hundred_screens_in_turn_leave_room_for_the_last() {
        let (mut app, screen) = screens(60);
        let before = counts();
        show(&mut app, screen, 1);
        let first = since(before);
        for number in 2..=99 {
            show(&mut app, screen, number);
            assert!(kept().0 <= 61, "screen {number}: {:?} kept", kept());
        }
        let before = counts();
        show(&mut app, screen, 100);
        let last = since(before);
        println!("first screen {first:?}, last {last:?} (kept, refused, reused, looked, dropped)");
        // Each row's second view keeps its width's style, the third reuses it; the first screen
        // keeps the rows' style too, which they reuse (from the second on, the site cache gives the
        // rows' compiles). The last drops the 60 the one before left, and looks at none else.
        assert_eq!(first, [61, 0, 118, 0, 0]);
        assert_eq!(last, [60, 0, 60, 60, 60]);
        show(&mut app, screen, 0);
        assert!(kept().0 <= 1 && all_held(), "{:?}", kept());
    }

    /// Removing and showing one text each frame, a screen of shared styles shown: a purge looks at
    /// what the text let go of alone, never at all that is kept.
    #[test]
    fn a_removal_looks_at_what_it_let_go_of() {
        let slot: Rc<Cell<Option<Signal<bool>>>> = Rc::default();
        let shared = slot.clone();
        let mut app = Headless::new(
            move || {
                let toggle = signal(false);
                shared.set(Some(toggle));
                view! { <Column>{widths(7, 150)}{move || toggle.get().then(|| view! { <Text style={{ fontSize: 15 }}>"t"</Text> })}</Column> }
            },
            None,
        );
        let toggle = slot.get().expect("the view ran");
        let kept_before = kept().0;
        let before = counts();
        for at in 0..40 {
            toggle.set(at % 2 == 0);
            app.advance(std::time::Duration::ZERO);
        }
        let frames = since(before);
        println!("{kept_before} kept; 40 frames {frames:?}");
        assert!(frames[LOOKED] <= 40, "{frames:?}");
    }

    /// Texts whose letter spacing a binding turns through 60 values over a colour of each one's
    /// own: a binding's values keep nothing, the memo does no work for them.
    #[test]
    fn a_cyclic_animation_keeps_nothing() {
        let slot: Rc<Cell<Option<Signal<u32>>>> = Rc::default();
        let shared = slot.clone();
        let mut app = Headless::new(
            move || {
                let frame = signal(0u32);
                shared.set(Some(frame));
                view! { <Column>{(0..40).map(|i| view! { <Text style={{ letterSpacing: move || f64::from(frame.get() % 60) / 10.0, color: format!("rgb({}, 20, 20)", i % 256) }}>"x"</Text> }).collect::<Vec<_>>()}</Column> }
            },
            None,
        );
        let frame = slot.get().expect("the view ran");
        let before = counts();
        for at in 1..=240 {
            frame.set(at);
            app.advance(std::time::Duration::ZERO);
        }
        let frames = since(before);
        println!("240 frames {frames:?}, kept {:?}", kept());
        assert_eq!(
            (frames[KEPT], frames[REFUSED], frames[LOOKED]),
            (0, 0, 0),
            "{frames:?}"
        );
    }

    /// Texts under a font a binding sizes each frame keep nothing either.
    #[test]
    fn texts_under_a_font_a_binding_sizes_keep_nothing() {
        let slot: Rc<Cell<Option<Signal<u32>>>> = Rc::default();
        let shared = slot.clone();
        let mut app = Headless::new(
            move || {
                let frame = signal(0u32);
                shared.set(Some(frame));
                view! { <Column style={{ fontSize: move || 12.0 + f64::from(frame.get() % 30) }}>{(0..40).map(|_| view! { <Row><Text>"x"</Text></Row> }).collect::<Vec<_>>()}</Column> }
            },
            None,
        );
        let frame = slot.get().expect("the view ran");
        let before = counts();
        for at in 1..=90 {
            frame.set(at);
            app.advance(std::time::Duration::ZERO);
        }
        let frames = since(before);
        println!("90 frames {frames:?}, kept {:?}", kept());
        assert_eq!(frames[KEPT], 0, "{frames:?}");
    }
}
