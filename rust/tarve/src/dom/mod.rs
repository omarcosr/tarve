//! The retained elements: an arena of what views built (elements, text, fragments marking a
//! dynamic region), mutated in place by signals. A change marks the element it touches (or the
//! native node that shows it: a text holding a changed run, a box whose children changed);
//! the next flush compiles only what was marked.
pub(crate) mod attr;
#[cfg(test)]
mod differential;
pub(crate) mod id;
pub(crate) mod kind;
#[cfg(test)]
mod moves;
mod node;
#[cfg(test)]
mod windows;

pub use node::Node;
pub(crate) use node::{Element, text_node, wrote};

use crate::event::Handler;
use crate::reactive;
use crate::style::{self, AnyKey, Style, StyleValue, Theme, ThemeChoice};
use attr::{AttrDef, AttrValue};
use id::NativeId;
use kind::{Content, Kind};
use rustc_hash::{FxHashMap, FxHashSet};
use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use tarve_native::host::{NodeStyle, ScrollOrientation};

/// An element's place in the arena, and the generation that place had when it was made.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub(crate) struct Key {
    pub(crate) index: u32,
    pub(crate) generation: u32,
}

#[derive(Clone, Copy)]
pub(crate) enum ElKind {
    Element(&'static Kind),
    /// Text: anonymous text in a box, or a piece of its text container's.
    Text,
    /// A dynamic region (a closure child, `Show`, `For`): its children stand in its place. Its
    /// owner (the region's), disposed with it.
    Fragment(Option<reactive::Id>),
}

/// It has a native node of its own.
pub(crate) const LIVE: u16 = 1;
/// It lays out inside an ancestor's text (phrasing in a text, or a text piece).
pub(crate) const INLINE: u16 = 1 << 1;
/// It is in the dirty queue.
pub(crate) const QUEUED: u16 = 1 << 2;
/// Its style read where it sits among its siblings (`first`, `odd`, …).
pub(crate) const USES_POSITION: u16 = 1 << 3;
/// Its style read the window's size (`md`, `portrait`, …).
pub(crate) const USES_VIEWPORT: u16 = 1 << 4;
/// Its node's accessible label is the text under it (a composed Button's): a text change below
/// compiles it again.
pub(crate) const LABELLED: u16 = 1 << 5;
/// Kept by its key through a region's run (`keyed`): out of its old place, not disposed with it.
pub(crate) const KEPT: u16 = 1 << 6;
/// A reactive prop writes its own props: a composite reading them follows them (`watched`).
pub(crate) const BOUND: u16 = 1 << 7;
/// Its own style is replaced whole (a reactive `style`): style-key props stay under it apart.
pub(crate) const REPLACED_STYLE: u16 = 1 << 8;
/// Its children are rich text styling its value (a textarea's `richText`): runs over the value,
/// never nodes of their own, so it compiles as a leaf.
pub(crate) const RICH: u16 = 1 << 9;
/// Built by a form control's tag (`<input>`, `<button>`, …: inline-text.ts `INLINE_CONTROLS`):
/// inside a text, a box laid out in its lines, whatever it expanded to.
pub(crate) const CONTROL_TAG: u16 = 1 << 10;
/// A block whose overflow scrolls: the scroll area, its content an element of its own inside it
/// (`elements::scroll_area`).
pub(crate) const SCROLL_AREA: u16 = 1 << 11;
/// The content a `SCROLL_AREA` holds (a fragment in its place once the block no longer scrolls),
/// or a block whose holder is its scroll area (`Kind::scroll_holder`).
pub(crate) const SCROLL_CONTENT: u16 = 1 << 12;
/// Its own style was replaced whole (`replace_style`) since a composite last took it for a part
/// (`taken_style`): a write equal to the style it held counts too.
pub(crate) const STYLE_WRITTEN: u16 = 1 << 13;
/// It took over another element's node (`take_over`): its node is named by that element's key
/// (`Dom::inherited`), not its own.
pub(crate) const INHERITS: u16 = 1 << 14;
/// A tag built it while a region ran: `rerun` tells it apart by where the tag is written
/// (`Dom::idents`).
pub(crate) const IDENT: u16 = 1 << 15;
/// Its own style changed.
pub(crate) const D_STYLE: u8 = 1;
/// Its text changed (a piece, a run).
pub(crate) const D_TEXT: u8 = 1 << 1;
/// A field other than style and text changed.
pub(crate) const D_PROPS: u8 = 1 << 2;
/// Its list of child nodes changed.
pub(crate) const D_CHILDREN: u8 = 1 << 3;
/// The font its parent passes down changed.
pub(crate) const D_FONT: u8 = 1 << 4;
/// The text of one of its anonymous text runs changed.
pub(crate) const D_RUNS: u8 = 1 << 5;
/// A field's value, as the app sets it or as native shows it, changed.
pub(crate) const D_VALUE: u8 = 1 << 6;
/// An option of the window changed (the `<Window>`'s title, limits, …): sent as window
/// commands, not as a node.
pub(crate) const D_WINDOW: u8 = 1 << 7;

pub(crate) struct El {
    pub parent: Option<Key>,
    pub kind: ElKind,
    pub children: Vec<Key>,
    pub text: Cow<'static, str>,
    pub style: Style,
    pub flags: u16,
    pub dirty: u8,
    /// The keys of `KEYED` (bit `i` for `KEYED[i]`) whose values in its own style fixed style-key
    /// props wrote and nothing wrote over since: what goes under its classes once they set the key.
    pub keyed: u32,
    pub compiled: Option<Box<Compiled>>,
    /// What few elements set (`Rare`), boxed on the first write.
    rare: Option<Box<Rare>>,
}

/// An element's fields few elements set, boxed together: an element setting none pays one pointer.
#[derive(Default)]
pub(crate) struct Rare {
    lists: Lists,
    /// The app's id for it (`id` prop): its native node's id.
    app_id: Option<Arc<str>>,
    /// Its `class`/`className`, compiled.
    classes: Option<Box<Classes>>,
    /// The style layers around its own style.
    layers: Option<Box<Layers>>,
}

pub(crate) type Attr = (&'static AttrDef, AttrValue);
pub(crate) type On = (&'static str, Handler);
/// What `El::take_attrs` and `El::take_handlers` give.
pub(crate) type Taken<T> = std::iter::Chain<std::option::IntoIter<T>, std::vec::IntoIter<T>>;

fn taken<T>(one: Option<T>, many: Vec<T>) -> Taken<T> {
    one.into_iter().chain(many)
}

/// An element's attributes and handlers. One attribute or one handler, what most elements having
/// any have, stays inline; more go into vectors, each made as a first push makes it, so no element
/// allocates more than with two vectors.
enum Lists {
    Many(Vec<Attr>, Vec<On>),
    Attr(Attr),
    On(On),
}

impl Default for Lists {
    fn default() -> Self {
        Self::Many(Vec::new(), Vec::new())
    }
}

/// A vector holding `entry` at the capacity a push gives an empty one.
#[expect(
    clippy::vec_init_then_push,
    reason = "`vec!` gives capacity 1, which the next push would move"
)]
fn pushed<T>(entry: T) -> Vec<T> {
    let mut list = Vec::new();
    list.push(entry);
    list
}

impl Lists {
    fn empty(&self) -> bool {
        matches!(self, Self::Many(attrs, handlers) if attrs.capacity() == 0 && handlers.capacity() == 0)
    }

    fn attrs(&self) -> &[Attr] {
        match self {
            Self::Many(attrs, _) => attrs,
            Self::Attr(attr) => std::slice::from_ref(attr),
            Self::On(_) => &[],
        }
    }

    fn attrs_mut(&mut self) -> &mut [Attr] {
        match self {
            Self::Many(attrs, _) => attrs,
            Self::Attr(attr) => std::slice::from_mut(attr),
            Self::On(_) => &mut [],
        }
    }

    fn handlers(&self) -> &[On] {
        match self {
            Self::Many(_, handlers) => handlers,
            Self::On(on) => std::slice::from_ref(on),
            Self::Attr(_) => &[],
        }
    }

    fn handlers_mut(&mut self) -> &mut [On] {
        match self {
            Self::Many(_, handlers) => handlers,
            Self::On(on) => std::slice::from_mut(on),
            Self::Attr(_) => &mut [],
        }
    }

    /// Its two vectors, an inline entry moved into its own.
    fn many(&mut self) -> (&mut Vec<Attr>, &mut Vec<On>) {
        if !matches!(self, Self::Many(..)) {
            *self = match std::mem::take(self) {
                Self::Attr(attr) => Self::Many(pushed(attr), Vec::new()),
                Self::On(on) => Self::Many(Vec::new(), pushed(on)),
                many => many,
            };
        }
        match self {
            Self::Many(attrs, handlers) => (attrs, handlers),
            Self::Attr(_) | Self::On(_) => unreachable!("made vectors above"),
        }
    }

    fn push_attr(&mut self, attr: Attr) {
        if self.empty() {
            *self = Self::Attr(attr);
        } else {
            self.many().0.push(attr);
        }
    }

    fn push_handler(&mut self, on: On) {
        if self.empty() {
            *self = Self::On(on);
        } else {
            self.many().1.push(on);
        }
    }

    fn remove_attr(&mut self, at: usize) -> Option<Attr> {
        match self {
            Self::Many(attrs, _) => (at < attrs.len()).then(|| attrs.remove(at)),
            Self::Attr(_) if at == 0 => match std::mem::take(self) {
                Self::Attr(attr) => Some(attr),
                _ => None,
            },
            _ => None,
        }
    }

    fn remove_handler(&mut self, at: usize) -> Option<On> {
        match self {
            Self::Many(_, handlers) => (at < handlers.len()).then(|| handlers.remove(at)),
            Self::On(_) if at == 0 => match std::mem::take(self) {
                Self::On(on) => Some(on),
                _ => None,
            },
            _ => None,
        }
    }

    fn retain_attrs(&mut self, mut keep: impl FnMut(&Attr) -> bool) {
        match self {
            Self::Many(attrs, _) => attrs.retain(keep),
            Self::Attr(attr) if !keep(attr) => *self = Self::default(),
            _ => {}
        }
    }

    fn take_attrs(&mut self) -> Taken<Attr> {
        match std::mem::take(self) {
            Self::Many(attrs, handlers) => {
                *self = Self::Many(Vec::new(), handlers);
                taken(None, attrs)
            }
            Self::Attr(attr) => taken(Some(attr), Vec::new()),
            on => {
                *self = on;
                taken(None, Vec::new())
            }
        }
    }

    fn take_handlers(&mut self) -> Taken<On> {
        match std::mem::take(self) {
            Self::Many(attrs, handlers) => {
                *self = Self::Many(attrs, Vec::new());
                taken(None, handlers)
            }
            Self::On(on) => taken(Some(on), Vec::new()),
            attr => {
                *self = attr;
                taken(None, Vec::new())
            }
        }
    }
}

/// The style keys props stand for (`style_key`: a Column's `gap`, a Text's `size`), whose fixed
/// values go straight into the own style while its classes leave them alone (`El::keyed`); a prop
/// standing for another key writes the layer under it.
const KEYED: [style::StyleKey; 22] = {
    use style::StyleKey::*;
    [
        Width,
        Height,
        MinWidth,
        MinHeight,
        MaxWidth,
        Flex,
        Align,
        Justify,
        Gap,
        Padding,
        Position,
        Radius,
        Background,
        Foreground,
        FontSize,
        FontWeight,
        FontFamily,
        TextDirection,
        BorderWidth,
        BorderColor,
        Focus,
        FocusVisible,
    ]
};

/// `El::keyed`'s bit for each style key: `KEYED`'s, none for another.
static KEYED_BITS: [u32; tarve_style::STYLE_KEY_COUNT] = {
    let mut bits = [0; tarve_style::STYLE_KEY_COUNT];
    let mut i = 0;
    while i < KEYED.len() {
        bits[KEYED[i] as usize] = 1 << i;
        i += 1;
    }
    bits
};

/// The keys of `KEYED` whose bits `bits` holds.
fn keyed_keys(mut bits: u32) -> impl Iterator<Item = style::StyleKey> {
    std::iter::from_fn(move || {
        let i = bits.checked_ilog2()?;
        bits &= !(1 << i);
        Some(KEYED[i as usize])
    })
}

/// An element's style layers around its own style, boxed together: an element without them pays
/// one pointer.
#[derive(Default)]
pub(crate) struct Layers {
    /// What props standing for style keys wrote (a Column's `gap`), apart from the own style
    /// once that is replaced whole or such a prop is reactive: the own style wins over it.
    pub under: Option<Style>,
    /// A style over the own style, which its writes never replace: a popup's `triggerStyle` on a
    /// trigger it adopts (popups.ts `{ ...trigger.style, ...triggerStyle }`).
    pub over: Option<Style>,
}

/// An element's `class` and `className` (joined in that order, as TSX joins them) and the style
/// they compile to.
#[derive(Default)]
pub(crate) struct Classes {
    values: [ClassValue; 2],
    pub style: Style,
}

/// A `class` or `className`: a string, or the style `view!` compiled a literal one to.
#[derive(Clone, Default, PartialEq)]
pub(crate) enum ClassValue {
    #[default]
    None,
    Text(String),
    Compiled(Style),
}

impl Classes {
    /// Takes the class strings `newer` was given since it was made (a slot it holds none of keeps
    /// this one's), and the style they compile to.
    pub(crate) fn absorb(&mut self, newer: Classes) {
        for (value, newer) in self.values.iter_mut().zip(newer.values) {
            if newer != ClassValue::None {
                *value = newer;
            }
        }
        self.style = self.compile();
    }

    fn compile(&self) -> Style {
        use tarve_style::classes::classes;
        match &self.values {
            [ClassValue::Text(class), ClassValue::Text(class_name)] => {
                classes(&format!("{class} {class_name}"))
            }
            values => values
                .iter()
                .fold(Style::new(), |style, value| match value {
                    ClassValue::None => style,
                    ClassValue::Text(text) => style.merge(&classes(text)),
                    ClassValue::Compiled(compiled) => style.merge(compiled),
                }),
        }
    }
}

/// What the last flush sent for a live element.
pub(crate) struct Compiled {
    pub native: &'static str,
    pub content: Content,
    /// Its node's style and the font it passes to its children (`style`, `font`).
    look: Look,
    pub text: String,
    /// It carried styled runs (sent by a patch, never by a node set).
    pub runs: bool,
    /// The runs it carried, once a flush compiled it again: what the next compile compares its own
    /// with (none from a first compile, so a text that never changes keeps no copy; its next
    /// compile sends its runs again).
    sent_runs: Option<Box<crate::compile::Runs>>,
    /// The elements owning its native children, in order.
    pub children: Vec<Key>,
    /// A field's value as native shows it.
    value: Option<String>,
    /// A field's count of the user's edits from the last `change` native sent (0 before one),
    /// and whether the value answering that change is still to go: what its next value carries
    /// (`NodeExtra::seen_edits`).
    edits: u32,
    answering: bool,
    /// It takes keyboard focus as a box (`focusable` on a view): its Escape and keys are its own.
    pub focus_target: bool,
    /// The axis its node scrolls along, which its own style decides for an overflow's scroll area.
    pub scroll: ScrollOrientation,
}

/// A compiled element's node style and font: its own, or those of the finished style it shares,
/// whose hold keeps that in the memo (`compile::font::Use`).
enum Look {
    Own {
        style: NodeStyle,
        font: Rc<crate::compile::Font>,
    },
    Shared(crate::compile::font::Use),
}

impl Compiled {
    /// What was sent for a node.
    #[expect(clippy::too_many_arguments, reason = "one field each")]
    pub(crate) fn new(
        native: &'static str,
        content: Content,
        style: NodeStyle,
        text: &str,
        runs: bool,
        font: Rc<crate::compile::Font>,
        children: Vec<Key>,
        focus_target: bool,
        scroll: ScrollOrientation,
        value: Option<String>,
        sent_runs: Option<Box<crate::compile::Runs>>,
    ) -> Self {
        Compiled {
            native,
            content,
            look: Look::Own { style, font },
            text: text.into(),
            runs,
            sent_runs,
            children,
            value,
            edits: 0,
            answering: false,
            focus_target,
            scroll,
        }
    }

    /// Its node's style.
    pub(crate) fn style(&self) -> &NodeStyle {
        match &self.look {
            Look::Own { style, .. } => style,
            Look::Shared(finished) => finished.node(),
        }
    }

    /// The font it passes to its children.
    pub(crate) fn font(&self) -> &Rc<crate::compile::Font> {
        match &self.look {
            Look::Own { font, .. } => font,
            Look::Shared(finished) => finished.font(),
        }
    }

    /// Holds `finished` for its style and font when they are the ones it shares.
    pub(crate) fn share(&mut self, finished: crate::compile::font::Use) {
        if let Look::Own { style, font } = &self.look
            && finished.gives(style, font)
        {
            self.look = Look::Shared(finished);
        }
    }

    /// A field's value as native shows it.
    pub(crate) fn value(&self) -> Option<&String> {
        self.value.as_ref()
    }

    /// The user's edits native counted at the field's last `change`, and whether the value
    /// answering it is still to go (`Compiled::edits`).
    pub(crate) fn edits(&self) -> (u32, bool) {
        (self.edits, self.answering)
    }

    /// A `change` of a field whose value the app holds: native's value, and with `edits` its
    /// count of the user's edits, which the value answering it carries.
    pub(crate) fn answer_change(&mut self, value: String, edits: Option<u32>) {
        self.value = Some(value);
        if let Some(edits) = edits {
            self.edits = edits;
            self.answering = true;
        }
    }

    /// Takes the count of edits a field's earlier compile kept, its answer gone.
    pub(crate) fn keep_edits(&mut self, edits: u32) {
        self.edits = edits;
    }

    /// The runs it carried (`Compiled::sent_runs`), taken for the next compile to compare.
    pub(crate) fn take_sent_runs(&mut self) -> Option<Box<crate::compile::Runs>> {
        self.sent_runs.take()
    }
}

/// The elements a run built, by what names them (`Dom::named_under`): what the next run's
/// elements take over.
#[derive(Default)]
pub(crate) struct Named {
    by_ident: FxHashMap<u64, Key>,
    by_id: FxHashMap<Arc<str>, Key>,
}

impl Named {
    /// The element the tag `ident` built.
    pub(crate) fn built_by(&self, ident: u64) -> Option<Key> {
        self.by_ident.get(&ident).copied()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.by_ident.is_empty() && self.by_id.is_empty()
    }

    /// Some element the run built was told apart (`identify`).
    pub(crate) fn identifies(&self) -> bool {
        !self.by_ident.is_empty()
    }
}

/// The native node of a disposed element the app named, kept for the flush (`Dom::settle_ids`).
struct Handed {
    /// The disposed element.
    key: Key,
    id: Arc<str>,
    compiled: Box<Compiled>,
}

/// The native id of a node that went, made text only if a removal needs it (an element the app
/// named keeps its name; another's id is a key's).
enum GoneId {
    Named(Arc<str>),
    Generated(Key),
}

/// What `Dom::present` found, kept through one settling: each element's answer, and the long
/// lists it read, as sets.
#[derive(Default)]
struct Presence {
    known: FxHashMap<Key, bool>,
    lists: FxHashMap<Key, FxHashSet<Key>>,
}

/// Where the node an element held at the last flush is (`Dom::fate`).
enum Fate {
    /// A live element holds it.
    Held(Key),
    /// It went: named as `Dom::gone_id` gives for this key.
    Gone(Key),
}

impl GoneId {
    fn text(&self) -> NativeId {
        match self {
            GoneId::Named(id) => id.to_string(),
            GoneId::Generated(key) => id::native_id(*key),
        }
    }
}

/// What a disposed element held of the app's (handlers, attribute values, what its reactive props
/// and id read), dropped outside the arena's borrow, in the order the element listed them
/// (`Rare`'s attributes, then its handlers).
#[derive(Default)]
pub(crate) struct AppData {
    _rare: Option<Box<Rare>>,
    _bindings: Option<Vec<KeptBinding>>,
    _bound_id: Option<BoundId>,
}

impl El {
    fn new(kind: ElKind) -> Self {
        Self {
            parent: None,
            kind,
            children: Vec::new(),
            text: Cow::Borrowed(""),
            style: Style::new(),
            flags: 0,
            dirty: 0,
            keyed: 0,
            compiled: None,
            rare: None,
        }
    }

    fn rare_mut(&mut self) -> &mut Rare {
        self.rare.get_or_insert_with(Default::default)
    }

    pub fn attrs(&self) -> &[Attr] {
        self.rare.as_deref().map_or(&[], |rare| rare.lists.attrs())
    }

    pub fn attrs_mut(&mut self) -> &mut [Attr] {
        match self.rare.as_deref_mut() {
            Some(rare) => rare.lists.attrs_mut(),
            None => &mut [],
        }
    }

    /// Adds an attribute (boxing `Rare` on first use).
    pub fn push_attr(&mut self, attr: Attr) {
        self.rare_mut().lists.push_attr(attr);
    }

    pub fn remove_attr(&mut self, at: usize) -> Option<Attr> {
        self.rare.as_deref_mut()?.lists.remove_attr(at)
    }

    pub fn retain_attrs(&mut self, keep: impl FnMut(&Attr) -> bool) {
        if let Some(rare) = self.rare.as_deref_mut() {
            rare.lists.retain_attrs(keep);
        }
    }

    pub fn take_attrs(&mut self) -> Taken<Attr> {
        match self.rare.as_deref_mut() {
            Some(rare) => rare.lists.take_attrs(),
            None => taken(None, Vec::new()),
        }
    }

    pub fn handlers(&self) -> &[On] {
        self.rare
            .as_deref()
            .map_or(&[], |rare| rare.lists.handlers())
    }

    pub fn handlers_mut(&mut self) -> &mut [On] {
        match self.rare.as_deref_mut() {
            Some(rare) => rare.lists.handlers_mut(),
            None => &mut [],
        }
    }

    /// Adds a handler (boxing `Rare` on first use).
    pub fn push_handler(&mut self, on: On) {
        self.rare_mut().lists.push_handler(on);
    }

    pub fn take_handlers(&mut self) -> Taken<On> {
        match self.rare.as_deref_mut() {
            Some(rare) => rare.lists.take_handlers(),
            None => taken(None, Vec::new()),
        }
    }

    /// The handler for `name` taken out of its handlers.
    pub fn remove_handler(&mut self, name: &str) -> Option<Handler> {
        let lists = &mut self.rare.as_deref_mut()?.lists;
        let at = lists
            .handlers()
            .iter()
            .position(|(known, _)| *known == name)?;
        lists.remove_handler(at).map(|(_, handler)| handler)
    }

    /// Its attributes and handlers as vectors, for what slices cannot do (putting back a list kept
    /// from a take, extending): an inline one moves into its vector, which it had with vectors alone.
    pub fn vectors(&mut self) -> (&mut Vec<Attr>, &mut Vec<On>) {
        self.rare_mut().lists.many()
    }

    /// The app's id for it (`id` prop): its native node's id.
    pub fn app_id(&self) -> Option<&Arc<str>> {
        self.rare.as_deref()?.app_id.as_ref()
    }

    /// Gives it `id` as its app id; the one it had.
    pub fn set_app_id(&mut self, id: Option<Arc<str>>) -> Option<Arc<str>> {
        if id.is_none() && self.rare.is_none() {
            return None;
        }
        std::mem::replace(&mut self.rare_mut().app_id, id)
    }

    pub fn take_app_id(&mut self) -> Option<Arc<str>> {
        self.rare.as_deref_mut()?.app_id.take()
    }

    /// Disposed with the element: a region's owner, which only a fragment has.
    pub fn owner(&self) -> Option<reactive::Id> {
        match self.kind {
            ElKind::Fragment(owner) => owner,
            _ => None,
        }
    }

    /// Gives a region's anchor (a fragment) its owner.
    pub fn set_owner(&mut self, owner: Option<reactive::Id>) {
        match &mut self.kind {
            ElKind::Fragment(slot) => *slot = owner,
            _ => debug_assert!(owner.is_none(), "only a fragment has an owner"),
        }
    }

    /// Its `class`/`className`, compiled.
    pub fn classes(&self) -> Option<&Classes> {
        self.rare.as_deref()?.classes.as_deref()
    }

    pub fn take_classes(&mut self) -> Option<Box<Classes>> {
        self.rare.as_deref_mut()?.classes.take()
    }

    pub fn set_classes(&mut self, classes: Option<Box<Classes>>) {
        if classes.is_some() || self.rare.is_some() {
            self.rare_mut().classes = classes;
        }
    }

    /// The style layers around its own style, which few elements have.
    pub fn layers(&self) -> Option<&Layers> {
        self.rare.as_deref()?.layers.as_deref()
    }

    /// Its layers, made on first use (boxing `Rare` too).
    pub fn layers_mut(&mut self) -> &mut Layers {
        self.rare_mut().layers.get_or_insert_with(Default::default)
    }

    /// Its layers if it has them, for writing.
    pub fn some_layers_mut(&mut self) -> Option<&mut Layers> {
        self.rare.as_deref_mut()?.layers.as_deref_mut()
    }

    /// What its style-key props wrote apart from its own style, if they wrote apart.
    pub fn under(&self) -> Option<&Style> {
        self.layers().and_then(|layers| layers.under.as_ref())
    }

    /// Its own style under its `over` layer, its classes under them (TSX's `jsx` folds classes into
    /// `style`, under its keys), its style-key props' layer under all (TSX writes such props before
    /// `...style`).
    pub fn own_style(&self) -> Style {
        let mut own = match self.layers().and_then(|layers| layers.over.as_ref()) {
            Some(over) => self.style.overlay(over),
            None => self.style.clone(),
        };
        if let Some(classes) = self.classes() {
            own = tarve_style::classes::compiled_with_style(&classes.style, &own);
        }
        match self.under() {
            Some(under) => under.overlay(&own),
            None => own,
        }
    }

    /// Whether its own style or its classes set `key` (TSX's `style`, which holds both).
    pub fn sets(&self, key: style::StyleKey) -> bool {
        self.written(key).is_some()
    }

    /// The value its own style, else its classes, give `key` (TSX's `style.key`).
    pub fn written(&self, key: style::StyleKey) -> Option<&StyleValue> {
        self.style
            .get(key)
            .or_else(|| self.classes()?.style.get(key))
    }

    pub fn element_kind(&self) -> Option<&'static Kind> {
        match self.kind {
            ElKind::Element(kind) => Some(kind),
            _ => None,
        }
    }

    pub fn is_text(&self) -> bool {
        matches!(self.kind, ElKind::Text)
    }

    pub fn attr(&self, name: &str) -> Option<&AttrValue> {
        self.attrs()
            .iter()
            .find(|(def, _)| def.name == name)
            .map(|(_, value)| value)
    }

    pub fn has_handler(&self, name: &str) -> bool {
        self.handlers().iter().any(|(known, _)| *known == name)
    }

    pub fn live(&self) -> bool {
        self.flags & LIVE != 0
    }

    /// Its `disabled`, as its props left it (a reader for `watched`).
    pub fn is_disabled(&self) -> bool {
        self.attr("disabled").is_some_and(AttrValue::as_bool)
    }

    /// Its style's (or its classes') `foreground` when that is a colour (TSX: a string; a reader
    /// for `watched`).
    #[allow(dead_code, reason = "the control ports read it")]
    pub fn own_ink(&self) -> Option<StyleValue> {
        self.own_style()
            .get(style::StyleKey::Foreground)
            .filter(|value| {
                matches!(
                    value,
                    StyleValue::Color(_) | StyleValue::Token(_) | StyleValue::Str(_)
                )
            })
            .cloned()
    }

    /// Its style's (or its classes') `textDirection` (a reader for `watched`).
    pub fn text_direction(&self) -> Option<String> {
        style::text(&self.own_style(), style::StyleKey::TextDirection).map(str::to_string)
    }
}

struct Slot {
    generation: u32,
    /// The `create!` call site that made its element (`compile::site`), in what was the slot's
    /// padding.
    site: u32,
    el: Option<El>,
}

/// A child of a box as native lays it out.
pub(crate) enum Item {
    Element(Key),
    /// Consecutive text, one anonymous text node, named after its first piece.
    Run(Vec<Key>),
}

impl Item {
    pub(crate) fn owner(&self) -> Key {
        match self {
            Self::Element(key) => *key,
            Self::Run(pieces) => pieces[0],
        }
    }
}

pub(crate) struct Dom {
    slots: Vec<Slot>,
    free: Vec<u32>,
    pub dirty: Vec<Key>,
    /// The flush's queue of dirty elements (`compile::flush`), kept between flushes for its room.
    pub queue: std::collections::BinaryHeap<std::cmp::Reverse<(usize, usize, Key)>>,
    /// Since the last flush, the native ids of nodes that went (their elements disposed, or renamed
    /// out of them) which their keys no longer give (`Dom::settle`).
    lost: FxHashMap<Key, GoneId>,
    /// Since the last flush, elements whose node another took over (`take`), and that one.
    taken: FxHashMap<Key, Key>,
    /// Since the last flush, elements that went whose node the element holding their id took
    /// (`settle_ids`), and that one.
    adopted: FxHashMap<Key, Key>,
    /// Live elements renamed since the last flush: the node their key stood for in the lists sent
    /// before went (`rename`).
    renamed: FxHashSet<Key>,
    pub root: Option<Key>,
    /// The theme tokens resolve to now: `theme_choice` as the system's setting picks it.
    pub theme: &'static Theme,
    pub theme_choice: ThemeChoice,
    /// The theme's focus ring.
    pub theme_ring: Style,
    /// Whether the system is dark, asked once a theme follows it.
    system_dark: Option<bool>,
    /// Asks the system whether it is dark (the window's host; a headless one says light).
    pub query_system: fn() -> bool,
    pub viewport: (f64, f64),
    /// Elements by the app's id for them (`id::scoped` in a window `open_window` opened).
    ids: FxHashMap<Arc<str>, Key>,
    /// The scoped id (`id::scoped`) of each element the app named in a window `open_window` opened.
    scoped: FxHashMap<Key, Arc<str>>,
    /// Elements named with an id another element held then (a region builds its next elements
    /// before the last ones go): the first of them still alive takes it when the holder goes; the
    /// flush gives the rest, true duplicates, ids of their own.
    pub(crate) waiting: Vec<(Arc<str>, Key)>,
    /// Native nodes of disposed elements the app named, removed at the flush unless the element
    /// holding the id by then takes the node over (TSX patches a node whose id stays).
    handed: Vec<Handed>,
    /// An id went to an element of another native kind in the main window: no mutation batch can
    /// say that (native neither creates and removes one id in a batch nor patches a node's kind),
    /// so the flush sends the window's tree whole, as TSX's `update` does. So does a batch native
    /// refused (`app::Recovery`).
    pub(crate) replace_root: bool,
    /// The roots of windows `open_window` opened whose trees go whole for the same reasons.
    pub(crate) replace_windows: Vec<Key>,
    /// How many elements are `LABELLED`.
    labelled: usize,
    /// Elements made as TitleBars and not disposed: with none, no window holds one
    /// (`components::window`) and nothing walks its tree to find out.
    pub(crate) title_bars: usize,
    /// A window option changed since the last commit.
    pub window_dirty: bool,
    /// Elements compiled since the count was last read (tests prove a change touched one node).
    pub compiled: usize,
    /// How many elements' styles read the window's size (`USES_VIEWPORT`).
    pub(crate) viewport_users: usize,
    /// The root's node was last compiled reporting its size because a style read it.
    pub(crate) root_viewport: bool,
    /// The versions of `BOUND` elements a composite watches (`watched`), bumped as reactive props
    /// write them.
    versions: FxHashMap<Key, reactive::Signal<u64>>,
    /// Elements whose props `hand_over` moved: where their bindings' later writes of the
    /// attributes it took go, and whether each was passed on (else it goes nowhere).
    forwards: FxHashMap<Key, Forward>,
    /// Versions of disposed elements, disposed outside the arena's borrow.
    gone_versions: Vec<reactive::Signal<u64>>,
    /// The reactive attributes of `BOUND` elements: what each reads and the binding writing it,
    /// for a composite to `take`.
    bindings: FxHashMap<Key, Vec<KeptBinding>>,
    /// The reactive ids of `BOUND` elements: what each reads and the binding renaming it, for an
    /// expansion to `take_id`.
    bound_ids: FxHashMap<Key, BoundId>,
    /// Versions of watched regions (`shows`) whose children changed, bumped once the arena is free.
    refilled: Vec<reactive::Signal<u64>>,
    /// The key whose made id names the node of each `INHERITS` element, and the element holding
    /// the node each such key names.
    inherited: FxHashMap<Key, Key>,
    heirs: FxHashMap<Key, Key>,
    /// Elements named early by the node they are to take over (`inherit_id`), till their run is
    /// placed.
    inheriting: FxHashSet<Key>,
    /// What `rerun` tells each `IDENT` element apart by, by slot.
    idents: Vec<u64>,
    /// Elements the native node of an element that went held (or that a disposed element held
    /// kept, `KEPT`): one no list holds after the flush went natively with it (`Dom::settle`).
    orphans: Vec<Key>,
}

/// A reactive id: what it reads, and the binding renaming the element.
type BoundId = (Rc<dyn Fn() -> String>, reactive::Effect);

/// Where `hand_over` sent an element's attributes, and whether it passed each one on.
type Forward = (Key, Vec<(&'static str, bool)>);
/// A reactive attribute: its definition, what it reads, and the binding writing it.
type KeptBinding = (
    &'static AttrDef,
    Rc<dyn Fn() -> AttrValue>,
    reactive::Effect,
);
/// A taken binding: what it read, and the effect that wrote it.
type Binding = (Rc<dyn Fn() -> AttrValue>, reactive::Effect);

thread_local! {
    static DOM: RefCell<Dom> = RefCell::new(Dom::new());
    /// Nodes dropped while the arena was busy: disposed once it is free.
    static DEFERRED: RefCell<Vec<Key>> = const { RefCell::new(Vec::new()) };
}

#[cfg(test)]
thread_local! {
    /// Children entries `unlist` looked at: work, not time.
    pub(crate) static UNLISTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The arena of this thread.
pub(crate) fn with<R>(f: impl FnOnce(&mut Dom) -> R) -> R {
    let (result, refilled) = DOM.with(|dom| {
        let mut dom = dom.borrow_mut();
        let result = f(&mut dom);
        // What reads them may run now: outside the arena's borrow.
        let refilled = if dom.refilled.is_empty() {
            Vec::new()
        } else {
            std::mem::take(&mut dom.refilled)
        };
        (result, refilled)
    });
    if !refilled.is_empty() {
        bump_versions(refilled);
    }
    result
}

/// The versions of the watched regions a change refilled, bumped once the arena is free: out of
/// line, as `with` is inlined at each of its callers.
#[inline(never)]
fn bump_versions(refilled: Vec<reactive::Signal<u64>>) {
    for version in refilled {
        version.update(|version| *version += 1);
    }
}

/// Whether `node` shows anything now (TSX's truthy `footer`, `actions`): fixed for elements and
/// text; for a region (a closure child, `Show`, `For`, …), followed as what it holds comes and
/// goes, regions inside it included. A region nobody asks about costs nothing more.
pub(crate) fn shows(node: &Node) -> crate::props::Prop<bool> {
    let keys = node.keys().to_vec();
    let regions = with(|dom| {
        keys.iter().any(|key| {
            dom.get(*key)
                .is_some_and(|el| matches!(el.kind, ElKind::Fragment(_)))
        })
    });
    if !regions {
        return crate::props::Prop::Static(!keys.is_empty());
    }
    let shows = reactive::computed(move || keys.iter().any(|key| shows_now(*key)));
    crate::props::Prop::Dynamic(Rc::new(move || shows.get()))
}

/// A region `shows` reads (`BOUND`): what changes its children bumps its version.
fn watched_region(el: &El) -> bool {
    el.flags & BOUND != 0 && matches!(el.kind, ElKind::Fragment(_))
}

/// Whether an element of `kind` is a TitleBar (`Dom::title_bars`).
pub(crate) fn is_title_bar(kind: ElKind) -> bool {
    matches!(kind, ElKind::Element(kind) if std::ptr::eq(kind, <crate::components::title_bar::TitleBarTag as crate::elements::Tag>::kind()))
}

/// Whether `key` shows anything now, reading the version of each region it goes through (marked
/// `BOUND`, so what changes its children bumps it).
fn shows_now(key: Key) -> bool {
    let region = with(|dom| {
        let el = dom.get_mut(key)?;
        if !matches!(el.kind, ElKind::Fragment(_)) {
            return Some(None);
        }
        el.flags |= BOUND;
        let children = el.children.clone();
        Some(Some((children, dom.version(key))))
    });
    match region {
        None => false,
        Some(None) => true,
        Some(Some((children, version))) => {
            if let Some(version) = version {
                version.get();
            }
            children.into_iter().any(shows_now)
        }
    }
}

/// The native kind and content `el` (of `kind`) compiles as: its kind's, or what the kind decides
/// for it, and a leaf while its children are rich text.
pub(crate) fn resolved(dom: &Dom, el: &El, kind: &Kind) -> (&'static str, Content) {
    let (native, content) = kind
        .resolve
        .map_or((kind.native, kind.content), |resolve| resolve(dom, el));
    (
        native,
        if el.flags & RICH != 0 {
            Content::Leaf
        } else {
            content
        },
    )
}

/// What `read` takes from element `key`'s own props (`El::is_disabled`, `El::own_ink`,
/// `El::text_direction`, …), for a composite to build from them as TSX re-renders it when they
/// change. Fixed when no reactive prop writes the element (no effect, no signal: a fixed prop
/// costs what it did); else read again after each such write, and what reads the result runs
/// again only when the value read changed (a `width` bound to a signal reruns nothing that reads
/// `disabled`). Read it after `hand_over`, off the element that holds the props then.
pub(crate) fn watched<T: Clone + PartialEq + 'static>(
    key: Key,
    read: impl Fn(&El) -> T + 'static,
) -> crate::props::Prop<T> {
    let (now, version) = with(|dom| (dom.get(key).map(&read), dom.version(key)));
    let now = now.expect("tarve: `watched` reads an element that is alive");
    let Some(version) = version else {
        return crate::props::Prop::Static(now);
    };
    let value = reactive::computed(move || {
        version.get();
        with(|dom| dom.get(key).map(&read))
    });
    crate::props::Prop::Dynamic(Rc::new(move || value.get().unwrap_or_else(|| now.clone())))
}

/// Sets element `key`'s `over` layer: a fixed one once, a reactive one (`bound`) each time it
/// changes, read again by what watches the element.
pub(crate) fn set_over(key: Key, style: Style, bound: bool) {
    let versions = with(|dom| {
        let layers = dom.get_mut(key)?.layers_mut();
        if layers.over.as_ref() == Some(&style) {
            return None;
        }
        layers.over = Some(style);
        dom.element_changed(key, D_STYLE);
        bound.then(|| dom.bound(key))
    });
    for version in versions.into_iter().flatten().flatten() {
        version.update(|version| *version += 1);
    }
}

/// `Element::take`: element `key`'s attribute `def`, off it from now on (its binding stopped), as
/// it was given.
pub(crate) fn take(key: Key, def: &'static AttrDef) -> Option<crate::props::Prop<AttrValue>> {
    let (taken, stopped) = with(|dom| {
        let stopped = dom.take_bindings(key, def);
        let el = dom.get_mut(key)?;
        let at = el
            .attrs()
            .iter()
            .position(|(known, _)| std::ptr::eq(*known, def));
        let value = at.and_then(|at| el.remove_attr(at)).map(|(_, value)| value);
        dom.element_changed(key, D_PROPS);
        let taken = match stopped.last() {
            Some((source, _)) => Some(crate::props::Prop::Dynamic(source.clone())),
            None => value.map(crate::props::Prop::Static),
        };
        Some((taken, stopped))
    })?;
    for (_, bound) in stopped {
        bound.dispose();
    }
    taken
}

/// `Element::take_id`: element `key`'s id, off it from now on (its binding stopped, the element
/// named by its key again), as it was given.
pub(crate) fn take_id(key: Key) -> Option<crate::props::Prop<String>> {
    let (taken, stopped) = with(|dom| {
        let bound = dom.bound_ids.remove(&key);
        let id = dom.get(key)?.app_id().cloned();
        dom.rename(key, None);
        let taken = match &bound {
            Some((source, _)) => Some(crate::props::Prop::Dynamic(source.clone())),
            None => id.map(|id| crate::props::Prop::Static(id.to_string())),
        };
        Some((taken, bound.map(|(_, bound)| bound)))
    })?;
    if let Some(bound) = stopped {
        bound.dispose();
    }
    taken
}

/// Disposes elements and what hangs from them: their subtrees, the owners tied to them, and
/// their native nodes (removed by the next flush).
pub(crate) fn dispose(keys: &[Key]) {
    if keys.is_empty() {
        return;
    }
    let busy = DOM.with(|dom| dom.try_borrow_mut().is_err());
    if busy {
        DEFERRED.with(|deferred| deferred.borrow_mut().extend_from_slice(keys));
        return;
    }
    let mut pending = keys.to_vec();
    while !pending.is_empty() {
        let (owners, dropped) = with(|dom| dom.dispose_many(&pending));
        // App data (handlers, shared values, owners) goes outside the arena's borrow.
        drop(dropped);
        crate::compile::site::drop_gone();
        reactive::dispose_ids(&owners);
        for version in with(|dom| std::mem::take(&mut dom.gone_versions)) {
            version.dispose();
        }
        pending = DEFERRED.with(|deferred| std::mem::take(&mut *deferred.borrow_mut()));
    }
}

impl Dom {
    fn new() -> Self {
        Self {
            slots: Vec::new(),
            free: Vec::new(),
            dirty: Vec::new(),
            queue: std::collections::BinaryHeap::new(),
            lost: FxHashMap::default(),
            taken: FxHashMap::default(),
            adopted: FxHashMap::default(),
            renamed: FxHashSet::default(),
            root: None,
            theme: style::LIGHT_THEME,
            theme_choice: ThemeChoice::LIGHT,
            theme_ring: style::theme_ring(style::LIGHT_THEME),
            system_dark: None,
            query_system: || false,
            viewport: (1120.0, 820.0),
            ids: FxHashMap::default(),
            scoped: FxHashMap::default(),
            waiting: Vec::new(),
            handed: Vec::new(),
            replace_root: false,
            replace_windows: Vec::new(),
            labelled: 0,
            title_bars: 0,
            window_dirty: false,
            compiled: 0,
            viewport_users: 0,
            root_viewport: false,
            versions: FxHashMap::default(),
            forwards: FxHashMap::default(),
            gone_versions: Vec::new(),
            bindings: FxHashMap::default(),
            bound_ids: FxHashMap::default(),
            refilled: Vec::new(),
            inherited: FxHashMap::default(),
            heirs: FxHashMap::default(),
            inheriting: FxHashSet::default(),
            idents: Vec::new(),
            orphans: Vec::new(),
        }
    }

    /// Back to a new app's state (the arena itself is emptied by disposing what it holds).
    pub(crate) fn reset(&mut self, query_system: fn() -> bool) {
        crate::compile::site::release_all();
        crate::compile::font::release_all();
        self.root = None;
        self.dirty.clear();
        self.forget_gone();
        self.replace_windows.clear();
        self.scoped.clear();
        self.waiting.clear();
        self.handed.clear();
        self.theme = style::LIGHT_THEME;
        self.theme_choice = ThemeChoice::LIGHT;
        self.theme_ring = style::theme_ring(style::LIGHT_THEME);
        self.system_dark = None;
        self.query_system = query_system;
        self.window_dirty = false;
        self.root_viewport = false;
        self.forwards.clear();
        self.versions.clear();
        self.gone_versions.clear();
        self.bindings.clear();
        self.bound_ids.clear();
    }

    /// A reactive prop wrote `key`'s own props (or those `hand_over` passes on): marks it `BOUND`,
    /// and gives the version a composite watching it reads (`watched`).
    pub(crate) fn bound(&mut self, key: Key) -> [Option<reactive::Signal<u64>>; 2] {
        let to = self
            .forwards
            .get(&key)
            .map(|(to, _)| *to)
            .filter(|to| *to != key);
        let mut mark = |key: Key| {
            self.get_mut(key)?.flags |= BOUND;
            self.versions.get(&key).copied()
        };
        [mark(key), to.and_then(mark)]
    }

    /// Keeps a reactive attribute's source and binding, for `take`.
    pub(crate) fn keep_binding(
        &mut self,
        key: Key,
        def: &'static AttrDef,
        source: Rc<dyn Fn() -> AttrValue>,
        bound: reactive::Effect,
    ) {
        self.bindings
            .entry(key)
            .or_default()
            .push((def, source, bound));
    }

    /// The attributes of `key` bound to reactive props, given now or left out for now.
    pub(crate) fn bound_attrs(&self, key: Key) -> Vec<&'static AttrDef> {
        self.bindings
            .get(&key)
            .into_iter()
            .flatten()
            .map(|(def, ..)| *def)
            .collect()
    }

    /// `key`'s reactive id: what it reads and the binding renaming the element.
    pub(crate) fn keep_id(
        &mut self,
        key: Key,
        source: Rc<dyn Fn() -> String>,
        bound: reactive::Effect,
    ) {
        self.bound_ids.insert(key, (source, bound));
    }

    /// The bindings of `key`'s attribute `def`, no longer kept.
    fn take_bindings(&mut self, key: Key, def: &'static AttrDef) -> Vec<Binding> {
        let Some(list) = self.bindings.get_mut(&key) else {
            return Vec::new();
        };
        let mut taken = Vec::new();
        list.retain(|(known, source, bound)| {
            if std::ptr::eq(*known, def) {
                taken.push((source.clone(), *bound));
                false
            } else {
                true
            }
        });
        taken
    }

    /// What `watched` reads to follow `key`'s own props: none while no reactive prop writes them
    /// (they stay as they are), else its version, made the first time.
    fn version(&mut self, key: Key) -> Option<reactive::Signal<u64>> {
        if self.get(key)?.flags & BOUND == 0 {
            return None;
        }
        // Owned by no computation: it lives as long as the element.
        Some(
            *self
                .versions
                .entry(key)
                .or_insert_with(|| reactive::unowned(|| reactive::signal(0))),
        )
    }

    /// The native id of `key`'s node: the app's id for it, else one made from its key (or from the
    /// key of the element whose node it took over).
    pub(crate) fn native_id(&self, key: Key) -> NativeId {
        match self
            .get(key)
            .map(|el| (el.app_id(), el.flags & INHERITS != 0))
        {
            Some((Some(id), _)) => id.to_string(),
            Some((None, true)) => id::native_id(self.id_key(key)),
            _ => id::native_id(key),
        }
    }

    /// The id of the node `key` held at the last flush, which went (`fate`).
    fn gone_id(&self, key: Key) -> NativeId {
        match if self.lost.is_empty() {
            None
        } else {
            self.lost.get(&key)
        } {
            Some(id) => id.text(),
            None => self.wire_id(key),
        }
    }

    /// The native id as a node set names it.
    pub(crate) fn shared_id(&self, key: Key) -> Arc<str> {
        match self
            .get(key)
            .map(|el| (el.app_id(), el.flags & INHERITS != 0))
        {
            Some((Some(id), _)) => id.clone(),
            Some((None, true)) => id::shared_native_id(self.id_key(key)),
            _ => id::shared_native_id(key),
        }
    }

    /// The key whose made id names `key`'s node: its own, or that of the element whose node it took
    /// over (`take_over`).
    pub(crate) fn id_key(&self, key: Key) -> Key {
        match self.get(key) {
            Some(el) if el.flags & INHERITS != 0 => {
                self.inherited.get(&key).copied().unwrap_or(key)
            }
            _ => key,
        }
    }

    /// `key`'s node's id in commands: its native id, scoped for an element the app named in a window
    /// `open_window` opened (`id::scoped`), so routing knows the window of a node named in several.
    pub(crate) fn wire_id(&self, key: Key) -> NativeId {
        match self.scoped_id(key) {
            Some(scoped) => scoped.to_string(),
            None => self.native_id(key),
        }
    }

    /// `wire_id` as a node set holds it.
    pub(crate) fn wire_shared_id(&self, key: Key) -> Arc<str> {
        match self.scoped_id(key) {
            Some(scoped) => scoped.clone(),
            None => self.shared_id(key),
        }
    }

    fn scoped_id(&self, key: Key) -> Option<&Arc<str>> {
        if self.scoped.is_empty() {
            None
        } else {
            self.scoped.get(&key)
        }
    }

    /// The id `ids` holds `key` under when the app names it `id`: scoped by the window it is in.
    fn held_id(&self, key: Key, id: &str) -> Arc<str> {
        let window = match self.scoped_id(key).and_then(|held| id::unscoped(held)) {
            Some((window, _)) => Some(Arc::from(window)),
            None => self.window_of(key),
        };
        match window {
            Some(window) => Arc::from(id::scoped(&window, id)),
            None => Arc::from(id),
        }
    }

    /// The window element `key` is in (`None`: the first): the one whose root its ancestors reach,
    /// else, not attached yet, the one the running code builds (api/window.rs `current_window`).
    fn window_of(&self, key: Key) -> Option<Arc<str>> {
        if !crate::api::other_windows() {
            return None;
        }
        let mut top = key;
        while let Some(parent) = self.get(top).and_then(|el| el.parent) {
            top = parent;
        }
        if Some(top) == self.root {
            return None;
        }
        crate::api::rooted_at(top).or_else(crate::api::current_window)
    }

    /// The element whose native node has id `id`: in the window the running code is in (a node's
    /// `wire_id` names its own).
    pub(crate) fn key_of(&self, id: &str) -> Option<Key> {
        match crate::api::current_window() {
            Some(window) if id::unscoped(id).is_none() => self.key_in(Some(&*window), id),
            _ => self.key_of_wire(id),
        }
    }

    /// The element whose node has `wire_id` `id`, wherever the running code is.
    pub(crate) fn key_of_wire(&self, id: &str) -> Option<Key> {
        match id::unscoped(id) {
            Some(_) => self.ids.get(id).copied(),
            None => self.key_in(None, id),
        }
    }

    /// Native's refusal `error` with each node it names by an id this app made (` on 6.0`) told
    /// by its element's tag or component as well (` on Scroll 6.0`). Made only when a refusal
    /// reaches the app.
    pub(crate) fn name_elements(&self, error: &str) -> String {
        let mut out = String::with_capacity(error.len() + 16);
        let mut rest = error;
        while let Some(at) = rest.find(" on ") {
            let (before, after) = rest.split_at(at + 4);
            out.push_str(before);
            let made = &after[..after
                .find(|c: char| !(c.is_ascii_digit() || c == '.'))
                .unwrap_or(after.len())];
            let kind = id::key_of(made)
                .and_then(|_| self.key_of_wire(made))
                .and_then(|key| self.get(key))
                .filter(|el| el.app_id().is_none())
                .and_then(El::element_kind);
            if let Some(kind) = kind {
                out.push_str(kind.name);
                out.push(' ');
            }
            rest = after;
        }
        out.push_str(rest);
        out
    }

    /// The element whose native node in `window` (`None`: the first) has id `id`.
    pub(crate) fn key_in(&self, window: Option<&str>, id: &str) -> Option<Key> {
        let scoped = window.map(|window| id::scoped(window, id));
        if let Some(key) = self.ids.get(scoped.as_deref().unwrap_or(id)) {
            return Some(*key);
        }
        let Some(key) = id::key_of(id) else {
            // An anonymous text's own run answers for the element it holds.
            return id
                .strip_suffix(id::OWN_RUN)
                .and_then(|node| self.key_in(window, node));
        };
        // The element that took over the node of the element `key` was (events on their way find it).
        if let Some(heir) = self.heirs.get(&key) {
            return Some(*heir);
        }
        // An element the app named answers to that name only, one that took a node over to its id.
        self.get(key)
            .filter(|el| el.app_id().is_none() && el.flags & INHERITS == 0)
            .map(|_| key)
    }

    /// Names `key` with the app's `id`, before its node is made; a node already made keeps its
    /// id. An id another element holds stays that element's (native ids are unique): `key` waits
    /// for it until the flush, taking it if the holder goes by then (`settle_ids`).
    pub(crate) fn set_app_id(&mut self, key: Key, id: &str) -> bool {
        let held = self.held_id(key, id);
        let taken = self
            .ids
            .get(&held)
            .is_some_and(|holder| *holder != key && self.alive(*holder));
        let before = self.scoped_id(key).cloned();
        let Some(el) = self.get_mut(key) else {
            return false;
        };
        if el.live() || el.app_id().map(|named| &**named) == Some(id) {
            return el.app_id().map(|named| &**named) == Some(id) && !taken;
        }
        let named = if id::unscoped(&held).is_some() {
            Arc::from(id)
        } else {
            held.clone()
        };
        if let Some(old) = el.set_app_id(Some(named)) {
            let old = before.unwrap_or(old);
            if self.ids.get(&old) == Some(&key) {
                self.ids.remove(&old);
            }
            self.waiting.retain(|(_, waiting)| *waiting != key);
        }
        if id::unscoped(&held).is_some() {
            self.scoped.insert(key, held.clone());
        }
        if taken {
            self.waiting.push((held, key));
            return false;
        }
        self.ids.insert(held, key);
        true
    }

    /// The id `ids` holds `key` under, named as it is now (`held_id`).
    fn held_now(&self, key: Key) -> Option<Arc<str>> {
        let id = self.get(key)?.app_id()?.clone();
        Some(self.scoped_id(key).cloned().unwrap_or(id))
    }

    /// A reactive `id` gave `id` (`None`: left out, the element named by its key again). Native
    /// names a node once: a live element gets a new node under the new id, its live children moved
    /// into it and the old node removed, as TSX's diff does; the window's root keeps its own. An
    /// id another element still holds is waited for (`set_app_id`); one freed is given to the
    /// element waiting for it.
    pub(crate) fn rename(&mut self, key: Key, id: Option<&str>) {
        let Some(el) = self.get(key) else {
            return;
        };
        if el.app_id().map(|named| &**named) == id {
            return;
        }
        // The element whose node holds its node: past the phrasing (a run of a text) a control in a
        // text lies in.
        let parent = self.text_root(key);
        // The window's root: a new root id is a new document (TSX sends it whole).
        let live = el.live() && parent.is_some();
        if el.live() && parent.is_none() && self.root == Some(key) {
            self.replace_root = true;
            // The flush compiles the whole tree anew (`compile::flush::replace`).
            if let Some(el) = self.get_mut(key) {
                el.flags &= !LIVE;
            }
        }
        if let (true, Some(parent)) = (live, parent) {
            let old = self.wire_id(key);
            // One batch cannot create a node under an id it removes.
            if let Some(id) = id
                && let held = self.held_id(key, id)
                && self
                    .lost
                    .values()
                    .any(|gone| matches!(gone, GoneId::Named(gone) if **gone == *held))
            {
                self.replace_for(key);
            }
            let el = self.get_mut(key).expect("alive");
            let read_viewport = el.flags & USES_VIEWPORT != 0;
            el.flags &= !(LIVE | QUEUED | USES_POSITION | USES_VIEWPORT);
            el.dirty = 0;
            let compiled = el.compiled.take();
            let named = self.held_now(key);
            if read_viewport {
                self.viewport_users -= 1;
            }
            // A node the app named goes to the element the flush gives its id, as a disposed
            // element's does (`settle_ids`): ids swapped, or one given to another element as this
            // one leaves it. Another goes, with what it holds that no list moves.
            match (named, compiled) {
                (Some(id), Some(compiled)) => self.handed.push(Handed { key, id, compiled }),
                (_, compiled) => {
                    self.orphans.extend(
                        compiled
                            .iter()
                            .flat_map(|compiled| compiled.children.iter().copied()),
                    );
                    self.lost.insert(key, GoneId::Named(Arc::from(old)));
                }
            }
            // Its parent lists it again under its new node, which may be another's old one (ids
            // swapped: no node made): its key stands for another node now (`Dom::settle`).
            self.renamed.insert(key);
            self.mark(parent, D_CHILDREN);
        }
        // Its node, if it took one over, went: it is named by its own key from now on.
        self.disinherit(key);
        let old = self.held_now(key);
        match id {
            Some(id) => {
                self.set_app_id(key, id);
            }
            None => {
                if self.get_mut(key).and_then(El::take_app_id).is_some()
                    && let Some(old) = &old
                    && self.ids.get(old) == Some(&key)
                {
                    self.ids.remove(old);
                }
                self.scoped.remove(&key);
                self.waiting.retain(|(_, waiting)| *waiting != key);
            }
        }
        if let Some(old) = old
            && !self.ids.contains_key(&old)
            && let Some(at) = self
                .waiting
                .iter()
                .position(|(waiting, heir)| *waiting == old && self.alive(*heir))
        {
            let (id, heir) = self.waiting.remove(at);
            self.ids.insert(id, heir);
        }
        if !live {
            self.element_changed(key, D_PROPS);
        }
        // What names it by its id in its own node compiles again: a group's radios and tabs.
        for member in crate::elements::group_members(self, key) {
            self.mark(member, D_PROPS);
        }
    }

    /// `key` needs a node no mutation batch can give it: the flush sends the tree of the window it
    /// is in whole (`replace_root`, `replace_windows`).
    pub(crate) fn replace_for(&mut self, key: Key) {
        let top = self.top(key);
        if self.root == Some(top) {
            self.replace_root = true;
        } else if crate::api::other_windows()
            && crate::api::rooted_at(top).is_some()
            && !self.replace_windows.contains(&top)
        {
            self.replace_windows.push(top);
        }
    }

    fn live(&self, key: Key) -> bool {
        self.get(key).is_some_and(El::live)
    }

    /// Before a flush compiles: each native node of a disposed element the app named goes to the
    /// element holding its id now, if that one will be a node of the same kind in its place (what
    /// it lists settled as that one lists its own, `Dom::settle`), else goes; an element still
    /// waiting for an id another holds gets one of its own.
    pub(crate) fn settle_ids(&mut self) {
        if self.handed.is_empty() && self.waiting.is_empty() {
            return;
        }
        for gone in std::mem::take(&mut self.handed) {
            let holder = self.ids.get(&gone.id).copied();
            match holder.filter(|heir| self.adoptable(*heir, &gone.compiled)) {
                Some(heir) => {
                    let block = gone.compiled.content == Content::Block;
                    let el = self.get_mut(heir).expect("adoptable");
                    el.compiled = Some(gone.compiled);
                    el.flags |= LIVE | USES_POSITION;
                    self.adopted.insert(gone.key, heir);
                    self.mark(
                        heir,
                        D_STYLE
                            | D_TEXT
                            | D_PROPS
                            | D_VALUE
                            | if block { D_CHILDREN } else { D_RUNS },
                    );
                }
                None => {
                    // An element of another kind holds the id now: a node of its own, which no batch can
                    // create while it removes the old one.
                    if let Some(heir) = holder {
                        self.replace_for(heir);
                    }
                    self.orphans.extend(gone.compiled.children.iter().copied());
                    self.lost.insert(gone.key, GoneId::Named(gone.id));
                }
            }
        }
        for (id, key) in std::mem::take(&mut self.waiting) {
            if self.held_now(key).as_ref() == Some(&id)
                && let Some(el) = self.get_mut(key)
            {
                el.set_app_id(None);
                self.scoped.remove(&key);
            }
        }
    }

    /// Runs `compile`, a window's tree compiled whole from `root` in the middle of a batch, with
    /// the ids it does not hold left to the flush: a disposed element's id no element in that tree
    /// holds, and an element out of it waiting for an id, as a later run of the batch may take or
    /// free those ids (`settle_ids`).
    pub(crate) fn ids_aside<R>(&mut self, root: Key, compile: impl FnOnce(&mut Self) -> R) -> R {
        if self.handed.is_empty() && self.waiting.is_empty() {
            return compile(self);
        }
        let outside = |dom: &Self, key: Option<Key>| key.is_none_or(|key| dom.top(key) != root);
        let (handed, now): (Vec<Handed>, Vec<Handed>) = std::mem::take(&mut self.handed)
            .into_iter()
            .partition(|gone| outside(self, self.ids.get(&gone.id).copied()));
        self.handed = now;
        let (waiting, now): (Vec<_>, Vec<_>) = std::mem::take(&mut self.waiting)
            .into_iter()
            .partition(|&(_, key)| outside(self, Some(key)));
        self.waiting = now;
        let compiled = compile(self);
        self.handed.extend(handed);
        self.waiting.extend(waiting);
        compiled
    }

    /// Whether `heir` (not live yet) shows as a node of `compiled`'s kind in a window's tree: not a
    /// run of an ancestor's text.
    fn adoptable(&self, heir: Key, compiled: &Compiled) -> bool {
        self.in_window(heir) && self.fits(heir, compiled)
    }

    /// Whether `heir` (not live yet) would show as a node of `compiled`'s kind where it is: not a
    /// run of an ancestor's text.
    fn fits(&self, heir: Key, compiled: &Compiled) -> bool {
        let Some(el) = self.get(heir) else {
            return false;
        };
        let Some(kind) = el.element_kind() else {
            return false;
        };
        if el.live() || kind.anonymous {
            return false;
        }
        let inline = el
            .parent
            .and_then(|parent| self.nearest_element(parent))
            .and_then(|parent| self.get(parent))
            .is_some_and(|parent| {
                parent.flags & INLINE != 0
                    || match (&parent.compiled, parent.element_kind()) {
                        (Some(compiled), _) => compiled.content == Content::Text,
                        (None, Some(kind)) => resolved(self, parent, kind).1 == Content::Text,
                        (None, None) => false,
                    }
            });
        let (native, content) = resolved(self, el, kind);
        !inline && native == compiled.native && content == compiled.content
    }

    /// The elements `keys` (what a tag built) were built by the tag `rerun` names `ident`.
    pub(crate) fn identify(&mut self, keys: &[Key], ident: u64) {
        for (index, &key) in keys.iter().enumerate() {
            let Some(el) = self.get_mut(key) else {
                continue;
            };
            el.flags |= IDENT;
            let at = key.index as usize;
            if at >= self.idents.len() {
                self.idents.resize(self.slots.len().max(at + 1), 0);
            }
            self.idents[at] = ident.wrapping_add(index as u64);
        }
    }

    /// What names the elements of `old` and below (`take_over`): the tag at a place that built
    /// each (`rerun`), and the app's id. A kept element and what it holds are not.
    pub(crate) fn named_under(&self, old: &[Key]) -> Named {
        let mut named = Named::default();
        for &key in old {
            self.walk(key, &mut |key, el| {
                if el.flags & KEPT != 0 {
                    return;
                }
                if let Some(id) = el.app_id() {
                    named.by_id.insert(id.clone(), key);
                }
                // One the app names too: a later run's element named early as its node (`inherit_id`).
                if el.flags & IDENT != 0 {
                    named
                        .by_ident
                        .entry(self.idents[key.index as usize])
                        .or_insert(key);
                }
            });
        }
        named
    }

    /// The element `heir` a tag builds where the last run's `gone` was built (`named_under`) is
    /// named as `gone`'s node is, from before its own build reads its id (a label naming its
    /// control, an uncontrolled radio's group): the id it takes over with the node. One the app
    /// names, or that names nothing it can take, keeps its own; one that takes no node over gets
    /// its own back (`settle_inherited`).
    pub(crate) fn inherit_id(&mut self, heir: Key, gone: Key) {
        let Some(old) = self.get(gone) else {
            return;
        };
        let origin = match old.app_id() {
            // The id the element was made with by its own key (a composite's, named as its root).
            Some(id) => match id::key_of(id) {
                Some(origin) => origin,
                None => return,
            },
            None => self.id_key(gone),
        };
        let Some(el) = self.get_mut(heir) else {
            return;
        };
        if el.app_id().is_some() || el.flags & INHERITS != 0 || el.live() {
            return;
        }
        el.flags |= INHERITS;
        self.inherited.insert(heir, origin);
        self.inheriting.insert(heir);
    }

    /// The runs placed now are settled (`take_over`): an element named early (`inherit_id`) that
    /// took no node over is named by its own key again.
    pub(crate) fn settle_inherited(&mut self) {
        if self.inheriting.is_empty() {
            return;
        }
        for key in std::mem::take(&mut self.inheriting) {
            if let Some(el) = self.get_mut(key)
                && el.flags & INHERITS != 0
            {
                el.flags &= !INHERITS;
                self.inherited.remove(&key);
            }
        }
    }

    /// A run built `new` in place of `old`, placed already: each new element takes over the old
    /// one written at the same place, its native node (patched, not made again: focus, caret,
    /// scroll and the events on their way stay) and its id. The same place: the element the same
    /// app id names, else the one the same tag at the same place built (`rerun`), else, among
    /// elements named neither way, the one at the same index of children that paired. A pair is of
    /// the same kind, shown as a node of the same kind. `named` is `named_under(old)`.
    pub(crate) fn take_over(&mut self, old: &[Key], new: &[Key], named: &Named) {
        self.take_over_all(&[(old, new, named)]);
    }

    /// `take_over` for several runs placed at once (a list's rows built again), what holds them
    /// listed once.
    pub(crate) fn take_over_all(&mut self, runs: &[(&[Key], &[Key], &Named)]) {
        let runs = || {
            runs.iter()
                .filter(|(old, new, _)| !old.is_empty() && !new.is_empty())
        };
        // What holds the new elements and arranges what it holds (a list, its items as the rows of
        // their markers) arranges them now, as it did the old ones at their first compile.
        let mut arranged: Vec<Key> = Vec::new();
        let mut seen: FxHashSet<Key> = FxHashSet::default();
        for &key in runs().flat_map(|(_, new, _)| new.iter()) {
            if let Some(holder) = self.native_parent(key)
                && seen.insert(holder)
            {
                crate::compile::arrange(self, holder);
                arranged.push(holder);
            }
        }
        let mut pairs: Vec<(Key, Key)> = Vec::new();
        let mut taken: FxHashSet<Key> = FxHashSet::default();
        for (old, new, named) in runs() {
            self.pair(
                old,
                new,
                &named.by_ident,
                &named.by_id,
                &mut taken,
                &mut pairs,
            );
        }
        // The native children each taken node listed, and the node holding the new elements, are
        // the new elements where they stayed under it (one that moved under another node goes from
        // its list as one removed would; a font it passes down reaches the new ones); a box lists
        // them again when they are others now.
        let heir_of: FxHashMap<Key, Key> = pairs.iter().copied().collect();
        let mut holders: Vec<Key> = pairs.iter().map(|&(_, heir)| heir).collect();
        let mut seen: FxHashSet<Key> = holders.iter().copied().collect();
        holders.extend(arranged.into_iter().filter(|holder| seen.insert(*holder)));
        for holder in holders {
            let Some((mut listed, content, asked)) = self.get_mut(holder).and_then(|el| {
                // Marked already, or not live: whether it lists others now changes nothing.
                let asked = el.flags & LIVE != 0 && el.dirty & D_CHILDREN == 0;
                el.compiled.as_mut().map(|compiled| {
                    (
                        std::mem::take(&mut compiled.children),
                        compiled.content,
                        asked,
                    )
                })
            }) else {
                continue;
            };
            for child in listed.iter_mut() {
                if let Some(&moved) = heir_of.get(child)
                    && self.live(moved)
                    && self.native_parent(moved) == Some(holder)
                {
                    *child = moved;
                }
            }
            let changed = asked
                && content == Content::Block
                && self
                    .items(holder)
                    .iter()
                    .map(Item::owner)
                    .ne(listed.iter().copied());
            if let Some(compiled) = self.get_mut(holder).and_then(|el| el.compiled.as_mut()) {
                compiled.children = listed;
            }
            if changed {
                self.mark(holder, D_CHILDREN);
            }
        }
    }

    /// What of `new` compiles otherwise than `old` did (`take`), as the marks a change of it
    /// makes: its props (attributes, handlers, what its tag built it as), its style, its text.
    fn differs(old: &El, new: &El) -> u8 {
        const BUILT: u16 =
            RICH | CONTROL_TAG | SCROLL_AREA | SCROLL_CONTENT | REPLACED_STYLE | LABELLED;
        let mut dirty = 0;
        let attrs = old.attrs().len() == new.attrs().len()
            && old
                .attrs()
                .iter()
                .zip(new.attrs())
                .all(|((a, x), (b, y))| std::ptr::eq(*a, *b) && x == y);
        let handlers = old.handlers().len() == new.handlers().len()
            && old
                .handlers()
                .iter()
                .zip(new.handlers())
                .all(|((a, _), (b, _))| a == b);
        if !attrs || !handlers || (old.flags ^ new.flags) & BUILT != 0 {
            dirty |= D_PROPS | D_VALUE;
        }
        let classes = match (old.classes(), new.classes()) {
            (None, None) => true,
            (Some(a), Some(b)) => a.values == b.values,
            _ => false,
        };
        let layers = match (old.layers(), new.layers()) {
            (None, None) => true,
            (Some(a), Some(b)) => a.under == b.under && a.over == b.over,
            _ => false,
        };
        if old.style != new.style || old.keyed != new.keyed || !classes || !layers {
            dirty |= D_STYLE;
        }
        if old.text != new.text {
            dirty |= D_TEXT;
        }
        dirty
    }

    /// The element whose node holds `key`'s: the nearest element above it.
    fn native_parent(&self, key: Key) -> Option<Key> {
        self.get(key)?
            .parent
            .and_then(|parent| self.nearest_element(parent))
    }

    /// Pairs the elements of `new` with those of `old` (`take_over`), and their children likewise.
    /// Whether each of `new` took over the one at its index of `old`, and only those.
    fn pair(
        &mut self,
        old: &[Key],
        new: &[Key],
        by_ident: &FxHashMap<u64, Key>,
        by_id: &FxHashMap<Arc<str>, Key>,
        taken: &mut FxHashSet<Key>,
        pairs: &mut Vec<(Key, Key)>,
    ) -> bool {
        let named = |el: &El| el.app_id().is_some() || el.flags & (IDENT | KEPT) != 0;
        let unnamed: Vec<Key> = old
            .iter()
            .copied()
            .filter(|&key| self.get(key).is_some_and(|el| !named(el)))
            .collect();
        let mut unnamed = unnamed.into_iter();
        let mut same = old.len() == new.len();
        for (index, &heir) in new.iter().enumerate() {
            let Some(el) = self.get(heir) else {
                same = false;
                continue;
            };
            // When the last run told none of its elements apart (a light run that kept nothing),
            // this one's take theirs over by their order.
            let partner = if let Some(id) = el.app_id() {
                by_id.get(id).copied()
            } else if el.flags & IDENT != 0 && !by_ident.is_empty() {
                by_ident.get(&self.idents[heir.index as usize]).copied()
            } else if el.flags & KEPT != 0 {
                None
            } else {
                unnamed.next()
            };
            let Some(gone) = partner.filter(|gone| *gone != heir && !taken.contains(gone)) else {
                same = false;
                continue;
            };
            if !self.pairs_with(gone, heir) {
                same = false;
                continue;
            }
            same &= old.get(index) == Some(&gone);
            taken.insert(gone);
            pairs.push((gone, heir));
            self.take(gone, heir);
            let from = self
                .get(gone)
                .map(|el| el.children.clone())
                .unwrap_or_default();
            let to = self
                .get(heir)
                .map(|el| el.children.clone())
                .unwrap_or_default();
            let kept = self.pair(&from, &to, by_ident, by_id, taken, pairs);
            // What lies under it shows in the node holding it (a text's runs and controls, a box's
            // runs of text): that compiles again unless each piece took over the one at its place
            // (one whose text changed marks it).
            if !kept {
                self.content_changed(heir, false);
            }
        }
        same
    }

    /// Whether `heir` can take `gone` over: of the same kind, named alike, and, for a node of its
    /// own, shown as a node of the same kind in its place (under a node shown already, in whichever
    /// window).
    fn pairs_with(&self, gone: Key, heir: Key) -> bool {
        let (Some(old), Some(new)) = (self.get(gone), self.get(heir)) else {
            return false;
        };
        let same = match (old.kind, new.kind) {
            (ElKind::Element(a), ElKind::Element(b)) => std::ptr::eq(a, b),
            (ElKind::Text, ElKind::Text) | (ElKind::Fragment(_), ElKind::Fragment(_)) => true,
            _ => false,
        };
        if !same || old.app_id() != new.app_id() || new.live() {
            return false;
        }
        let placed = || {
            self.native_parent(heir)
                .and_then(|parent| self.get(parent))
                .is_some_and(El::live)
        };
        match (&old.compiled, old.live()) {
            (Some(compiled), true) if new.element_kind().is_some() => {
                placed() && self.fits(heir, compiled)
            }
            (Some(_), true) => new.is_text() && placed(),
            (_, live) => !live,
        }
    }

    /// `heir` takes over `gone`'s node and id (`take_over`): `gone` goes without them. What `heir`
    /// shows otherwise than `gone` did, and what `gone` waited to send, compiles at the flush.
    fn take(&mut self, gone: Key, heir: Key) {
        self.inheriting.remove(&heir);
        let (Some(old), Some(new)) = (self.get(gone), self.get(heir)) else {
            return;
        };
        // An uncontrolled field shows what was typed in it, not its default again (`keep_text`).
        let uncontrolled = |el: &El| {
            el.attrs()
                .iter()
                .any(|(def, _)| std::ptr::eq(*def, &crate::elements::attrs::TYPED))
        };
        let typed = (uncontrolled(old) && uncontrolled(new))
            .then(|| {
                old.attrs()
                    .iter()
                    .find(|(def, _)| def.name == "value")
                    .cloned()
            })
            .flatten();
        if let Some(typed) = typed
            && let Some(new) = self.get_mut(heir)
        {
            match new
                .attrs_mut()
                .iter_mut()
                .find(|(def, _)| def.name == typed.0.name)
            {
                Some(slot) => *slot = typed,
                None => new.push_attr(typed),
            }
        }
        let (Some(old), Some(new)) = (self.get(gone), self.get(heir)) else {
            return;
        };
        let marks = Self::differs(old, new) | old.dirty;
        let text = new.is_text();
        let Some(old) = self.get_mut(gone) else {
            return;
        };
        let compiled = old.compiled.take();
        let live = old.flags & LIVE != 0;
        let carried = old.flags & (USES_POSITION | USES_VIEWPORT | INLINE);
        let inherited = old.flags & INHERITS != 0;
        old.flags &= !(LIVE | QUEUED | INHERITS);
        old.dirty = 0;
        match old.app_id().cloned() {
            Some(id) => {
                if self.ids.get(&id) == Some(&gone) {
                    self.ids.insert(id, heir);
                    self.waiting.retain(|(_, waiting)| *waiting != heir);
                }
            }
            None => {
                let origin = if inherited {
                    self.inherited.remove(&gone).unwrap_or(gone)
                } else {
                    gone
                };
                self.heirs.insert(origin, heir);
                self.inherited.insert(heir, origin);
                if let Some(el) = self.get_mut(heir) {
                    el.flags |= INHERITS;
                }
            }
        }
        let Some(el) = self.get_mut(heir) else {
            return;
        };
        // `gone`'s count goes when it is freed.
        let counted = live && carried & USES_VIEWPORT != 0 && el.flags & USES_VIEWPORT == 0;
        if live {
            el.flags |= carried | LIVE;
            el.compiled = compiled;
            self.taken.insert(gone, heir);
        } else {
            el.flags |= carried & INLINE;
        }
        if counted {
            self.viewport_users += 1;
        }
        if text {
            // A piece of text (a run's first piece is live, the others not): what shows it
            // compiles again when it reads otherwise.
            if marks & D_TEXT != 0 {
                self.content_changed(heir, false);
            }
        } else if live && marks != 0 {
            self.mark(heir, marks);
        }
    }

    /// `key`'s node went (`rename`): it no longer takes the id of a node it took over.
    fn disinherit(&mut self, key: Key) {
        let Some(el) = self.get_mut(key) else {
            return;
        };
        if el.flags & INHERITS == 0 {
            return;
        }
        el.flags &= !INHERITS;
        if let Some(origin) = self.inherited.remove(&key)
            && self.heirs.get(&origin) == Some(&key)
        {
            self.heirs.remove(&origin);
        }
    }

    /// Whether `key` is in a window's tree: the first's, or one `open_window` opened.
    fn in_window(&self, key: Key) -> bool {
        let top = self.top(key);
        self.root == Some(top)
            || (crate::api::other_windows() && crate::api::rooted_at(top).is_some())
    }

    /// The element `key`'s ancestors end at (it, with none).
    fn top(&self, key: Key) -> Key {
        let mut top = key;
        while let Some(parent) = self.get(top).and_then(|el| el.parent) {
            top = parent;
        }
        top
    }

    /// Whether the root reports its size: a style read the window's size, or the theme follows
    /// the system's appearance (which TSX reads through the same environment hook).
    pub(crate) fn root_reports_size(&self) -> bool {
        self.viewport_users > 0 || matches!(self.theme_choice, ThemeChoice::System { .. })
    }

    /// The window's theme is now `choice`.
    pub(crate) fn set_theme_choice(&mut self, choice: ThemeChoice) {
        self.theme_choice = choice;
        self.apply_theme();
    }

    /// The system turned dark or light.
    pub(crate) fn set_system_dark(&mut self, dark: bool) {
        if self.system_dark == Some(dark) {
            return;
        }
        self.system_dark = Some(dark);
        self.apply_theme();
    }

    /// Resolves the theme choice; a new theme compiles every node again, and the window's colour
    /// scheme follows it.
    fn apply_theme(&mut self) {
        let theme = match self.theme_choice {
            ThemeChoice::Theme(theme) => theme,
            ThemeChoice::System { light, dark } => {
                let query = self.query_system;
                if *self.system_dark.get_or_insert_with(query) {
                    dark
                } else {
                    light
                }
            }
        };
        if std::ptr::eq(theme, self.theme) {
            return;
        }
        self.theme = theme;
        self.theme_ring = style::theme_ring(theme);
        self.window_dirty = true;
        let live: Vec<Key> = self
            .slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| {
                slot.el
                    .as_ref()
                    .is_some_and(|el| el.live() && matches!(el.kind, ElKind::Element(_)))
            })
            .map(|(index, slot)| Key {
                index: index as u32,
                generation: slot.generation,
            })
            .collect();
        for key in live {
            self.mark(key, D_STYLE | D_RUNS);
        }
    }

    /// Marks `key` as labelled by the text under it (or not).
    pub(crate) fn set_labelled(&mut self, key: Key, labelled: bool) {
        let Some(el) = self.get_mut(key) else {
            return;
        };
        let was = el.flags & LABELLED != 0;
        if was == labelled {
            return;
        }
        if labelled {
            el.flags |= LABELLED;
            self.labelled += 1;
        } else {
            el.flags &= !LABELLED;
            self.labelled -= 1;
        }
    }

    pub(crate) fn create(&mut self, kind: ElKind) -> Key {
        self.create_at(kind, 0)
    }

    /// An element `site` made (`compile::site`; 0: none).
    pub(crate) fn create_at(&mut self, kind: ElKind, site: u32) -> Key {
        if is_title_bar(kind) {
            self.title_bars += 1;
        }
        let el = El::new(kind);
        match self.free.pop() {
            Some(index) => {
                let slot = &mut self.slots[index as usize];
                slot.el = Some(el);
                slot.site = site;
                Key {
                    index,
                    generation: slot.generation,
                }
            }
            None => {
                let index = u32::try_from(self.slots.len()).expect("elements fit in u32");
                self.slots.push(Slot {
                    generation: 0,
                    site,
                    el: Some(el),
                });
                Key {
                    index,
                    generation: 0,
                }
            }
        }
    }

    /// The site `key` was made by (0: none).
    pub(crate) fn site(&self, key: Key) -> u32 {
        match self.slots.get(key.index as usize) {
            Some(slot) if slot.generation == key.generation => slot.site,
            _ => 0,
        }
    }

    pub(crate) fn text(&mut self, text: Cow<'static, str>) -> Key {
        let key = self.create(ElKind::Text);
        if let Some(el) = self.get_mut(key) {
            el.text = text;
        }
        key
    }

    pub(crate) fn get(&self, key: Key) -> Option<&El> {
        let slot = self.slots.get(key.index as usize)?;
        if slot.generation != key.generation {
            return None;
        }
        slot.el.as_ref()
    }

    pub(crate) fn get_mut(&mut self, key: Key) -> Option<&mut El> {
        let slot = self.slots.get_mut(key.index as usize)?;
        if slot.generation != key.generation {
            return None;
        }
        slot.el.as_mut()
    }

    pub(crate) fn alive(&self, key: Key) -> bool {
        self.get(key).is_some()
    }

    /// Live elements, for tests that check nothing leaks.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn len(&self) -> usize {
        self.slots.iter().filter(|slot| slot.el.is_some()).count()
    }

    /// Live elements of an element kind, texts and fragments, and the bytes the arena holds for slots
    /// no element uses, for tests that count what rows hold.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn kinds(&self) -> ([usize; 3], usize) {
        let mut kinds = [0; 3];
        for el in self.slots.iter().filter_map(|slot| slot.el.as_ref()) {
            kinds[match el.kind {
                ElKind::Element(_) => 0,
                ElKind::Text => 1,
                ElKind::Fragment(_) => 2,
            }] += 1;
        }
        (
            kinds,
            (self.slots.capacity() - kinds.iter().sum::<usize>()) * std::mem::size_of::<Slot>(),
        )
    }

    /// What the live elements keep, by part: bytes as mimalloc's size classes hold them (a
    /// measurement's breakdown; shared values, the style data and the font, are not counted).
    #[cfg(test)]
    pub(crate) fn anatomy(&self) -> Vec<(&'static str, usize)> {
        use std::mem::size_of;
        // mimalloc's block for `n` bytes: 8-byte steps to 64, then four sizes per doubling.
        fn block(n: usize) -> usize {
            match n {
                0 => 0,
                1..=64 => n.div_ceil(8) * 8,
                _ => {
                    let step = (1usize << (usize::BITS - 1 - (n - 1).leading_zeros())) / 4;
                    n.div_ceil(step) * step
                }
            }
        }
        let mut parts: Vec<(&'static str, usize)> = [
            "slot (El inline)",
            "children list",
            "text",
            "attributes",
            "handlers (list)",
            "classes box",
            "layers box",
            "app id",
            "compiled box",
            "compiled text",
            "compiled children",
            "compiled value/runs",
            "rare box",
        ]
        .into_iter()
        .map(|name| (name, 0))
        .collect();
        for el in self.slots.iter().filter_map(|slot| slot.el.as_ref()) {
            parts[0].1 += size_of::<Slot>();
            parts[1].1 += block(el.children.capacity() * size_of::<Key>());
            if let Cow::Owned(text) = &el.text {
                parts[2].1 += block(text.capacity());
            }
            if el.classes().is_some() {
                parts[5].1 += block(size_of::<Classes>());
            }
            if el.layers().is_some() {
                parts[6].1 += block(size_of::<Layers>());
            }
            if let Some(id) = el.app_id() {
                parts[7].1 += block(id.len() + 16);
            }
            if let Some(rare) = &el.rare {
                parts[12].1 += block(size_of::<Rare>());
                if let Lists::Many(attrs, handlers) = &rare.lists {
                    parts[3].1 += block(attrs.capacity() * size_of::<Attr>());
                    parts[4].1 += block(handlers.capacity() * size_of::<On>());
                }
            }
            if let Some(compiled) = &el.compiled {
                parts[8].1 += block(size_of::<Compiled>());
                parts[9].1 += block(compiled.text.capacity());
                parts[10].1 += block(compiled.children.capacity() * size_of::<Key>());
                parts[11].1 += block(compiled.value.as_ref().map_or(0, String::capacity))
                    + compiled
                        .sent_runs
                        .as_ref()
                        .map_or(0, |_| block(size_of::<crate::compile::Runs>()));
            }
        }
        parts.push((
            "idents (per slot)",
            self.idents.capacity() * size_of::<u64>(),
        ));
        parts
    }

    /// How many live elements hold n handlers and n attributes (index n, the last bucket 8 or more):
    /// a measurement's counts.
    #[cfg(test)]
    pub(crate) fn list_lengths(&self) -> ([usize; 9], [usize; 9]) {
        let (mut handlers, mut attrs) = ([0; 9], [0; 9]);
        for el in self.slots.iter().filter_map(|slot| slot.el.as_ref()) {
            handlers[el.handlers().len().min(8)] += 1;
            attrs[el.attrs().len().min(8)] += 1;
        }
        (handlers, attrs)
    }

    /// How many live elements set each of the fields few elements set: live elements, handlers, app
    /// id, owner, any of those three, owner without handlers or id, handlers or id, attributes,
    /// classes, layers (a measurement's counts).
    #[cfg(test)]
    pub(crate) fn rare_fields(&self) -> [usize; 10] {
        let mut counts = [0; 10];
        for el in self.slots.iter().filter_map(|slot| slot.el.as_ref()) {
            let (handlers, id, owner) = (
                !el.handlers().is_empty(),
                el.app_id().is_some(),
                el.owner().is_some(),
            );
            for (i, set) in [
                true,
                handlers,
                id,
                owner,
                handlers || id || owner,
                owner && !handlers && !id,
                handlers || id,
                !el.attrs().is_empty(),
                el.classes().is_some(),
                el.layers().is_some(),
            ]
            .into_iter()
            .enumerate()
            {
                counts[i] += usize::from(set);
            }
        }
        counts
    }

    /// Appends detached `keys` as `parent`'s last children.
    pub(crate) fn append(&mut self, parent: Key, keys: &[Key]) {
        if keys.is_empty() || !self.alive(parent) {
            return;
        }
        for &key in keys {
            if let Some(el) = self.get_mut(key) {
                el.parent = Some(parent);
            }
        }
        let mut watched = false;
        if let Some(el) = self.get_mut(parent) {
            // A first list takes only the room it needs: most elements keep the children they get.
            if el.children.is_empty() {
                el.children = keys.to_vec();
            } else {
                el.children.extend_from_slice(keys);
            }
            watched = watched_region(el);
        }
        if watched {
            self.refill(parent);
        }
        self.content_changed(parent, true);
    }

    /// A region `shows` watches changed what it holds: its version goes up once the arena is free.
    fn refill(&mut self, key: Key) {
        if let Some(version) = self.versions.get(&key) {
            self.refilled.push(*version);
        }
    }

    /// Makes `keys` `parent`'s children; returns the old children it no longer holds (detached,
    /// for the caller to dispose).
    pub(crate) fn replace_children(&mut self, parent: Key, keys: Vec<Key>) -> Vec<Key> {
        let Some(el) = self.get_mut(parent) else {
            return Vec::new();
        };
        if el.children == keys {
            return Vec::new();
        }
        let watched = watched_region(el);
        let old = std::mem::take(&mut el.children);
        // Those it held let go of it and those it holds now take it, so one it held and holds no
        // more is left with another parent or none.
        for &key in &old {
            if let Some(child) = self.get_mut(key)
                && child.parent == Some(parent)
            {
                child.parent = None;
            }
        }
        for &key in &keys {
            if let Some(child) = self.get_mut(key) {
                child.parent = Some(parent);
            }
        }
        let removed: Vec<Key> = old
            .into_iter()
            .filter(|&key| {
                self.get(key)
                    .is_none_or(|child| child.parent != Some(parent))
            })
            .collect();
        if let Some(el) = self.get_mut(parent) {
            el.children = keys;
        }
        if watched {
            self.refill(parent);
        }
        self.content_changed(parent, true);
        removed
    }

    /// Sets a text piece; marks what shows it.
    pub(crate) fn set_text(&mut self, key: Key, text: Cow<'static, str>) {
        let Some(el) = self.get_mut(key) else {
            return;
        };
        if el.text == text {
            return;
        }
        el.text = text;
        self.content_changed(key, false);
    }

    /// Sets the style value at `path` (a key, or a key of a nested style); marks the element.
    pub(crate) fn set_style(&mut self, key: Key, path: &[AnyKey], value: StyleValue) {
        let Some(el) = self.get_mut(key) else {
            return;
        };
        if let Some(AnyKey::Style(name)) = path.first() {
            el.keyed &= !KEYED_BITS[*name as usize];
        }
        if style::set_path(&mut el.style, path, value) {
            self.element_changed(key, D_STYLE);
        }
    }

    /// Writes `style`'s keys over the element's own style, whole.
    pub(crate) fn write_style(&mut self, key: Key, style: &Style) {
        let Some(el) = self.get_mut(key) else {
            return;
        };
        if style.is_empty() {
            return;
        }
        for name in keyed_keys(el.keyed) {
            if style.contains(name) {
                el.keyed &= !KEYED_BITS[name as usize];
            }
        }
        el.style = el.style.overlay(style);
        self.element_changed(key, D_STYLE);
    }

    /// Sets the element's `class` (`slot` 0) or `className` (1).
    pub(crate) fn set_class(&mut self, key: Key, slot: usize, value: ClassValue) {
        let Some(el) = self.get_mut(key) else {
            return;
        };
        let classes = el
            .rare
            .get_or_insert_with(Default::default)
            .classes
            .get_or_insert_with(Default::default);
        if classes.values[slot] == value {
            return;
        }
        classes.values[slot] = value;
        let style = classes.compile();
        if style == classes.style {
            return;
        }
        // What fixed style-key props wrote where the classes now set a key goes under them, as TSX's
        // `jsx` folds classes into `style`, over such props (as `replaces_style` keeps them apart).
        let set = keyed_keys(el.keyed)
            .filter(|&name| style.contains(name))
            .fold(0, |bits, name| bits | KEYED_BITS[name as usize]);
        classes.style = style;
        if set != 0 {
            el.keyed &= !set;
            let mut written = Style::new();
            for name in keyed_keys(set) {
                if let Some(value) = el.style.remove(name) {
                    written.set(name, value);
                }
            }
            let under = el.layers_mut().under.get_or_insert_with(Style::new);
            *under = written.overlay(under);
        }
        self.element_changed(key, D_STYLE);
    }

    /// Props standing for style keys (`style_key`: a Column's `gap`, a Text's `size`), under the
    /// own style, in the element's `under` layer from now on: kept apart once its own style is
    /// replaced whole (a reactive `style`), with what they wrote into the own style so far.
    fn under(&mut self, key: Key) -> Option<&mut Style> {
        let layers = self.get_mut(key)?.layers_mut();
        Some(layers.under.get_or_insert_with(Style::new))
    }

    /// A fixed prop standing for style key `name` (`style_key`): where the own style and the
    /// classes set none. Written into the own style while that is only ever written over and the
    /// classes leave `name` alone (as cheap as a style key; `set_class` moves it under classes that
    /// come to set it), else into the layer under them.
    pub(crate) fn style_key(&mut self, key: Key, name: style::StyleKey, value: StyleValue) {
        let Some(el) = self.get_mut(key) else {
            return;
        };
        let bit = KEYED_BITS[name as usize];
        if bit != 0
            && el.under().is_none()
            && el.flags & REPLACED_STYLE == 0
            && !el
                .classes()
                .is_some_and(|classes| classes.style.contains(name))
        {
            if !el.style.contains(name) && style::set_path(&mut el.style, &[name.into()], value) {
                el.keyed |= bit;
                self.element_changed(key, D_STYLE);
            }
            return;
        }
        self.set_under(key, name, value);
    }

    /// A reactive prop standing for style key `name` wrote `value`: in the layer under the own
    /// style and the classes, which win while they set `name` (nothing to compile then).
    pub(crate) fn set_under(&mut self, key: Key, name: style::StyleKey, value: StyleValue) {
        let Some(under) = self.under(key) else {
            return;
        };
        if style::set_path(under, &[name.into()], value)
            && self.get(key).is_some_and(|el| !el.sets(name))
        {
            self.element_changed(key, D_STYLE);
        }
    }

    /// A reactive prop standing for style key `name` was left out (`Prop::maybe`): the key's
    /// fallback shows again.
    pub(crate) fn unset_under(&mut self, key: Key, name: style::StyleKey) {
        let Some(el) = self.get_mut(key) else {
            return;
        };
        let Some(under) = el
            .some_layers_mut()
            .and_then(|layers| layers.under.as_mut())
            .filter(|under| under.contains(name))
        else {
            return;
        };
        under.remove(name);
        if !el.sets(name) {
            self.element_changed(key, D_STYLE);
        }
    }

    /// The element's own style is replaced whole from now on (a reactive `style`): what fixed
    /// style-key props wrote into it so far goes to the layer under it.
    pub(crate) fn replaces_style(&mut self, key: Key) {
        let Some(el) = self.get_mut(key) else {
            return;
        };
        el.flags |= REPLACED_STYLE;
        el.keyed = 0;
        let written = std::mem::take(&mut el.style);
        if written.is_empty() {
            return;
        }
        let Some(under) = self.under(key) else {
            return;
        };
        *under = written.overlay(under);
    }

    /// Replaces the element's own style.
    pub(crate) fn replace_style(&mut self, key: Key, style: Style) {
        let Some(el) = self.get_mut(key) else {
            return;
        };
        el.flags |= STYLE_WRITTEN;
        if el.style == style {
            return;
        }
        el.style = style;
        el.keyed = 0;
        self.element_changed(key, D_STYLE);
    }

    /// Whether `children` hold elements (through fragments), not only text.
    pub(crate) fn holds_elements(&self, children: &[Key]) -> bool {
        children.iter().any(|&child| match self.get(child) {
            Some(El {
                kind: ElKind::Element(_),
                ..
            }) => true,
            Some(El {
                kind: ElKind::Fragment(_),
                children,
                ..
            }) => self.holds_elements(children),
            _ => false,
        })
    }

    /// Sets an attribute; marks the element with `dirty`.
    pub(crate) fn set_attr(
        &mut self,
        key: Key,
        def: &'static AttrDef,
        value: AttrValue,
        dirty: u8,
    ) {
        self.write_attr(key, def, Some(value), dirty);
    }

    /// `set_attr`, or with `None` the attribute taken off (a prop left out, `Prop::maybe`).
    pub(crate) fn write_attr(
        &mut self,
        mut key: Key,
        def: &'static AttrDef,
        value: Option<AttrValue>,
        dirty: u8,
    ) {
        if !self.forwards.is_empty()
            && let Some((to, taken)) = self.forwards.get(&key)
            && let Some((_, passed)) = taken.iter().find(|(name, _)| *name == def.name)
        {
            if !passed {
                return;
            }
            key = *to;
        }
        let Some(el) = self.get_mut(key) else {
            return;
        };
        let at = el
            .attrs()
            .iter()
            .position(|(known, _)| std::ptr::eq(*known, def));
        match (at, value) {
            (Some(at), Some(value)) if el.attrs()[at].1 == value => return,
            (Some(at), Some(value)) => el.attrs_mut()[at].1 = value,
            (None, Some(value)) => el.push_attr((def, value)),
            (Some(at), None) => drop(el.remove_attr(at)),
            (None, None) => return,
        }
        self.element_changed(key, dirty);
    }

    /// An element's own value changed: it compiles again, or the text it is a run of.
    pub(crate) fn element_changed(&mut self, key: Key, dirty: u8) {
        let Some(el) = self.get(key) else {
            return;
        };
        if el.flags & INLINE != 0 {
            if let Some(root) = self.text_root(key) {
                self.mark(root, D_TEXT);
            }
        } else if el.flags & LIVE == 0 {
            if let Some(leaf) = self.drawing_leaf(key) {
                self.mark(leaf, D_PROPS);
            }
        } else {
            self.mark(key, dirty);
        }
    }

    /// The live leaf above `key` that draws what it holds (an svg its shapes), when the nearest
    /// live element above it is one.
    fn drawing_leaf(&self, key: Key) -> Option<Key> {
        let mut at = self.get(key)?.parent;
        while let Some(current) = at {
            let el = self.get(current)?;
            if let Some(compiled) = &el.compiled {
                return (compiled.content == Content::Leaf).then_some(current);
            }
            at = el.parent;
        }
        None
    }

    /// What is under `key` changed (`structure`: which nodes, else only text): marks the native
    /// node that shows it, and the labels made of the text above it.
    pub(crate) fn content_changed(&mut self, key: Key, structure: bool) {
        if self.labelled > 0 {
            self.label_changed(key);
        }
        let Some(element) = self.nearest_element(key) else {
            return;
        };
        let Some(el) = self.get(element) else {
            return;
        };
        if el.flags & INLINE != 0 {
            if let Some(root) = self.text_root(element) {
                self.mark(root, D_TEXT);
            }
            return;
        }
        let Some(compiled) = &el.compiled else {
            if let Some(leaf) = self.drawing_leaf(element) {
                self.mark(leaf, D_PROPS);
            }
            return;
        };
        match compiled.content {
            Content::Text => self.mark(element, D_TEXT),
            Content::Block => self.mark(element, if structure { D_CHILDREN } else { D_RUNS }),
            Content::Leaf => self.mark(element, D_PROPS),
        }
    }

    /// Text at or under `key` changed: the elements labelled by it (it and above) compile again.
    fn label_changed(&mut self, key: Key) {
        let mut at = Some(key);
        while let Some(current) = at {
            let Some(el) = self.get(current) else {
                return;
            };
            at = el.parent;
            if el.flags & LABELLED != 0 {
                self.mark(current, D_PROPS);
            }
        }
    }

    /// `key` if it is an element, else the nearest element above it.
    pub(crate) fn nearest_element(&self, key: Key) -> Option<Key> {
        let mut at = key;
        loop {
            let el = self.get(at)?;
            if let ElKind::Element(_) = el.kind {
                return Some(at);
            }
            at = el.parent?;
        }
    }

    /// The element whose native text holds the inline element `key`.
    fn text_root(&self, key: Key) -> Option<Key> {
        let mut at = self.get(key)?.parent?;
        loop {
            let element = self.nearest_element(at)?;
            let el = self.get(element)?;
            if el.flags & INLINE == 0 {
                return Some(element);
            }
            at = el.parent?;
        }
    }

    /// Queues a live element to compile again for `dirty`.
    pub(crate) fn mark(&mut self, key: Key, dirty: u8) {
        let Some(el) = self.get_mut(key) else {
            return;
        };
        if el.flags & LIVE == 0 {
            return;
        }
        el.dirty |= dirty;
        if el.flags & QUEUED == 0 {
            el.flags |= QUEUED;
            self.dirty.push(key);
        }
    }

    /// The native items of a box: child elements, and runs of consecutive text, through
    /// fragments.
    pub(crate) fn items(&self, key: Key) -> Vec<Item> {
        let mut items = Vec::new();
        let mut run = Vec::new();
        self.collect_items(key, &mut items, &mut run);
        if !run.is_empty() {
            items.push(Item::Run(run));
        }
        items
    }

    fn collect_items(&self, key: Key, items: &mut Vec<Item>, run: &mut Vec<Key>) {
        let Some(el) = self.get(key) else {
            return;
        };
        for &child in &el.children {
            let Some(child_el) = self.get(child) else {
                continue;
            };
            match child_el.kind {
                ElKind::Fragment(_) => self.collect_items(child, items, run),
                ElKind::Text => run.push(child),
                ElKind::Element(_) => {
                    if !run.is_empty() {
                        items.push(Item::Run(std::mem::take(run)));
                    }
                    items.push(Item::Element(child));
                }
            }
        }
    }

    /// `key`'s subtree no longer has native nodes (they were removed): it compiles as new when
    /// it shows again.
    pub(crate) fn unmount(&mut self, key: Key) {
        let Some(el) = self.get_mut(key) else {
            return;
        };
        let read_viewport = el.flags & USES_VIEWPORT != 0;
        let changed = el.dirty != 0;
        el.flags &= !(LIVE | INLINE | QUEUED | USES_POSITION | USES_VIEWPORT);
        el.dirty = 0;
        let compiled = el.compiled.take();
        let children = el.children.clone();
        if read_viewport {
            self.viewport_users -= 1;
        }
        for child in children {
            self.unmount(child);
        }
        // Children its node held that it no longer does (taken off since the last flush) went with it.
        if changed && let Some(compiled) = compiled {
            self.orphans.extend(compiled.children.iter().copied());
        }
    }

    /// The end of a flush. What the nodes of `relisted` (each element whose list the flush sent
    /// again, with the list it sent before) no longer list, and what the nodes that went held
    /// (`orphans`), each settled once against where its element is now: one still in a window's
    /// tree as the lists stand (`present`) moved, another node goes, removed where the node listing
    /// it stays (inside one that goes it goes with it); its element, alive, shows next as a new
    /// node. Gives the removals, and the elements that lost their node (unmounted: what the batch
    /// changed under them goes with them; their heirs keep the ids they took over till
    /// `disinherit_under`).
    pub(crate) fn settle(
        &mut self,
        relisted: FxHashMap<Key, Vec<Key>>,
    ) -> (Vec<NativeId>, Vec<Key>) {
        let mut removes = Vec::new();
        let mut lost = Vec::new();
        if relisted.is_empty() && self.orphans.is_empty() {
            self.forget_gone();
            return (removes, lost);
        }
        let mut presence = Presence::default();
        // What each list dropped whose node goes, with the element listing it: an element's that went
        // (or was renamed), and one out of the tree now.
        let mut gone: Vec<(Key, Key)> = Vec::new();
        let mut held: Vec<(Key, Key)> = Vec::new();
        // What stays held in a window's tree (moved), with the element whose list dropped it (none
        // for one whose holder went), when batches go to more than one window: it may have moved
        // between them (`crossed`).
        let mut windows: Option<bool> = None;
        let mut moved: Vec<(Option<Key>, Key)> = Vec::new();
        // Whether an element alive left the tree: else each element listing what went stays (no
        // element alive is inside one that went).
        let mut detached = !self.orphans.is_empty() || !self.renamed.is_empty();
        for (&parent, old) in &relisted {
            let Some(new) = self
                .get(parent)
                .and_then(|el| el.compiled.as_ref())
                .map(|compiled| &compiled.children)
            else {
                continue;
            };
            let kept = new.starts_with(old);
            let set: Option<FxHashSet<Key>> =
                (!kept && new.len() > 16).then(|| new.iter().copied().collect());
            for &key in old.iter() {
                let listed = kept
                    || match &set {
                        Some(set) => set.contains(&key),
                        None => new.contains(&key),
                    };
                if listed && (self.renamed.is_empty() || !self.renamed.contains(&key)) {
                    continue;
                }
                match self.fate(key) {
                    Fate::Held(owner) if self.present(owner, &mut presence) => {
                        if *windows.get_or_insert_with(crate::api::routes_windows) {
                            moved.push((Some(parent), owner));
                        }
                    }
                    Fate::Held(owner) => {
                        detached = true;
                        held.push((parent, owner));
                    }
                    Fate::Gone(key) => {
                        detached |= self.alive(key);
                        gone.push((parent, key));
                    }
                }
            }
        }
        for (parent, owner) in held {
            if self.present(parent, &mut presence) {
                removes.push(self.wire_id(owner));
            }
            lost.push(owner);
        }
        for (parent, key) in gone {
            if !detached || self.present(parent, &mut presence) {
                removes.push(self.gone_id(key));
            }
        }
        let mut orphans = std::mem::take(&mut self.orphans);
        while let Some(key) = orphans.pop() {
            match self.fate(key) {
                Fate::Held(owner) if !self.present(owner, &mut presence) => lost.push(owner),
                Fate::Held(owner) => {
                    if *windows.get_or_insert_with(crate::api::routes_windows) {
                        moved.push((None, owner));
                    }
                }
                // A kept fragment's nodes are what it holds.
                Fate::Gone(_) => {
                    if let Some(el) = self.get(key)
                        && matches!(el.kind, ElKind::Fragment(_))
                    {
                        orphans.extend_from_slice(&el.children);
                    }
                }
            }
        }
        for (parent, owner) in moved {
            self.crossed(parent, owner, &mut presence, &mut removes);
        }
        lost.retain(|key| {
            let live = self.live(*key);
            if live {
                self.unmount(*key);
            }
            live
        });
        self.forget_gone();
        (removes, lost)
    }

    /// An element held in a window's tree (`present`) that a list dropped (`parent`, the element
    /// listing it) or whose holder went, when batches go to more than one window: in another window
    /// than the one holding its node (`api::node_window`), it moved between them. The window it is
    /// in gets its tree whole; the one it left removes its node where `parent` stays, or gets its
    /// tree whole too when a remove of that id would reach another window (one that opened with it
    /// took the id).
    fn crossed(
        &mut self,
        parent: Option<Key>,
        owner: Key,
        presence: &mut Presence,
        removes: &mut Vec<NativeId>,
    ) {
        let id = self.wire_id(owner);
        let held = crate::api::node_window(&id);
        let now = self.window_of(owner);
        if held.as_ref() != Some(&now) {
            self.replace_for(owner);
        }
        let Some(parent) = parent.filter(|&parent| self.present(parent, presence)) else {
            return;
        };
        let was = self.window_of(parent);
        if was == now {
            return;
        }
        if held == Some(was) {
            removes.push(id);
        } else {
            self.replace_for(parent);
        }
    }

    /// A window's tree went whole (`compile::flush::replace`), compiled again from its `root` after
    /// `unmount`: each live element out of it now whose node its old nodes held (the orphans from
    /// `from` on, which `unmount` gave) went with them, and shows next as a new node; so does one
    /// that went from it before and is in no window's tree.
    pub(crate) fn settle_replaced(&mut self, from: usize, root: Key) {
        let mut lost = Vec::new();
        let mut at = 0;
        while let Some(&key) = self.orphans.get(at) {
            let held = at >= from;
            at += 1;
            if let Fate::Held(owner) = self.fate(key)
                && self.top(owner) != root
                && (held || !self.in_window(owner))
            {
                self.unmount(owner);
                lost.push(owner);
            }
        }
        self.orphans.truncate(from);
        self.disinherit_under(&lost);
    }

    /// The elements under `lost`, which lost their nodes, are named by their own keys from now on:
    /// a node of its own, not one they took over.
    pub(crate) fn disinherit_under(&mut self, lost: &[Key]) {
        let mut heirs = Vec::new();
        for &key in lost {
            self.walk(key, &mut |key, el| {
                if el.flags & INHERITS != 0 {
                    heirs.push(key);
                }
            });
        }
        for heir in heirs {
            self.disinherit(heir);
        }
    }

    /// How many orphans wait for the flush (`settle_replaced` settles those after).
    pub(crate) fn orphan_count(&self) -> usize {
        self.orphans.len()
    }

    /// The flush sends a window's tree whole instead of the batch that listed again the nodes of
    /// `relisted` (each element's old list): what those lists held settles with it, as orphans
    /// (`settle_replaced`).
    pub(crate) fn drop_relisted(&mut self, relisted: FxHashMap<Key, Vec<Key>>) {
        for old in relisted.into_values() {
            self.orphans.extend_from_slice(&old);
        }
    }

    /// Whether one of `keys` was renamed since the last flush (a list holding it stands for
    /// another node).
    pub(crate) fn renamed_among(&self, keys: &[Key]) -> bool {
        !self.renamed.is_empty() && keys.iter().any(|key| self.renamed.contains(key))
    }

    /// What the flush settles is settled (or the app ends).
    pub(crate) fn forget_gone(&mut self) {
        self.lost.clear();
        self.taken.clear();
        self.adopted.clear();
        self.renamed.clear();
        self.orphans.clear();
    }

    /// Where the node `key` held at the last flush is: held by a live element (it, one that took it
    /// over, or the one holding the id of the element it went with), else gone.
    fn fate(&self, mut key: Key) -> Fate {
        if !self.taken.is_empty() {
            while let Some(&heir) = self.taken.get(&key) {
                key = heir;
            }
        }
        if !self.adopted.is_empty()
            && let Some(&heir) = self.adopted.get(&key)
        {
            return Fate::Held(heir);
        }
        match self.get(key) {
            Some(el) if el.live() && (self.renamed.is_empty() || !self.renamed.contains(&key)) => {
                Fate::Held(key)
            }
            _ => Fate::Gone(key),
        }
    }

    /// Whether `key`'s node stays in a window's tree as the flush left the lists: each node from it
    /// up listed by the one holding it (`holder`), up to a window's root (the one node of its kind).
    fn present(&self, key: Key, presence: &mut Presence) -> bool {
        let mut chain = Vec::new();
        let mut at = key;
        let found = loop {
            if let Some(&known) = presence.known.get(&at) {
                break known;
            }
            chain.push(at);
            if self
                .get(at)
                .and_then(|el| el.compiled.as_ref())
                .is_some_and(|compiled| compiled.native == "window")
            {
                break true;
            }
            let Some(holder) = self.holder(at) else {
                break false;
            };
            let Some(list) = self
                .get(holder)
                .and_then(|el| el.compiled.as_ref())
                .map(|compiled| &compiled.children)
            else {
                break false;
            };
            let listed = if list.len() <= 16 {
                list.contains(&at)
            } else {
                presence
                    .lists
                    .entry(holder)
                    .or_insert_with(|| list.iter().copied().collect())
                    .contains(&at)
            };
            if !listed {
                break false;
            }
            at = holder;
        };
        for key in chain {
            presence.known.insert(key, found);
        }
        found
    }

    /// The element whose node holds `key`'s natively: its nearest element that is no run of a text.
    fn holder(&self, key: Key) -> Option<Key> {
        let mut at = self.get(key)?.parent;
        while let Some(parent) = at {
            let el = self.get(parent)?;
            if matches!(el.kind, ElKind::Element(_)) && el.flags & INLINE == 0 {
                return Some(parent);
            }
            at = el.parent;
        }
        None
    }

    /// The window's size changed: what read it compiles again.
    pub(crate) fn viewport_changed(&mut self, viewport: (f64, f64)) {
        if self.viewport == viewport {
            return;
        }
        self.viewport = viewport;
        let users: Vec<Key> = self
            .slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| {
                slot.el
                    .as_ref()
                    .is_some_and(|el| el.flags & USES_VIEWPORT != 0)
            })
            .map(|(index, slot)| Key {
                index: index as u32,
                generation: slot.generation,
            })
            .collect();
        for key in users {
            self.mark(key, D_STYLE);
        }
    }

    /// How many elements are above `key`.
    pub(crate) fn depth(&self, key: Key) -> usize {
        let mut depth = 0;
        let mut at = self.get(key).and_then(|el| el.parent);
        while let Some(parent) = at {
            depth += 1;
            at = self.get(parent).and_then(|el| el.parent);
        }
        depth
    }

    /// Sets `key`'s handler `name`; the one it replaces, to drop outside the arena's borrow.
    pub(crate) fn set_handler(
        &mut self,
        key: Key,
        name: &'static str,
        handler: Handler,
    ) -> Option<Handler> {
        let el = self.get_mut(key)?;
        match el
            .handlers_mut()
            .iter_mut()
            .find(|(known, _)| *known == name)
        {
            Some(slot) => Some(std::mem::replace(&mut slot.1, handler)),
            None => {
                el.push_handler((name, handler));
                None
            }
        }
    }

    /// Moves the attributes and handlers of `from` that `pass` names to `to` (what a composite
    /// component's TSX spreads on an inner element: a Select's ARIA on its trigger) and drops the
    /// rest. Its style and classes stay (TSX's `jsx` makes classes style, which stays with the
    /// element). What reactive props write `from` later goes the same way (`to`, or nowhere).
    /// Returns the handlers let go, to drop outside the arena's borrow.
    pub(crate) fn hand_over(
        &mut self,
        from: Key,
        to: Key,
        pass: impl Fn(&str) -> bool,
    ) -> Vec<Handler> {
        let Some(el) = self.get_mut(from) else {
            return Vec::new();
        };
        let attrs = el.take_attrs();
        let handlers = el.take_handlers();
        let bound = el.flags & BOUND != 0;
        self.mark(from, D_PROPS);
        let mut taken = Vec::with_capacity(if bound { attrs.size_hint().0 } else { 0 });
        for (def, value) in attrs {
            let passed = pass(def.name);
            if bound {
                taken.push((def.name, passed));
            }
            if passed {
                self.set_attr(to, def, value, D_PROPS);
            }
        }
        if bound {
            // A reactive attribute left out for now (`Prop::maybe`) goes the same way once given.
            for (def, _, _) in self.bindings.get(&from).into_iter().flatten() {
                if !taken.iter().any(|(name, _)| *name == def.name) {
                    taken.push((def.name, pass(def.name)));
                }
            }
            if let Some(el) = self.get_mut(to) {
                el.flags |= BOUND;
            }
            self.forwards.insert(from, (to, taken));
        }
        let mut dropped = Vec::new();
        for (name, handler) in handlers {
            if pass(name) {
                dropped.extend(self.set_handler(to, name, handler));
            } else {
                dropped.push(handler);
            }
        }
        dropped
    }

    /// Moves the attributes of `from` that `pass` names to `to` (a scroll area's content takes the
    /// props that are not its box's), and what reactive props write of them later. Moving them back
    /// to the element they were moved from ends that.
    pub(crate) fn move_attrs(&mut self, from: Key, to: Key, pass: impl Fn(&str) -> bool) {
        if self
            .forwards
            .get(&to)
            .is_some_and(|(target, _)| *target == from)
        {
            self.forwards.remove(&to);
        }
        let Some(el) = self.get_mut(from) else {
            return;
        };
        let (moved, kept): (Vec<_>, Vec<_>) = el.take_attrs().partition(|(def, _)| pass(def.name));
        if !kept.is_empty() {
            *el.vectors().0 = kept;
        }
        let taken: Vec<(&'static str, bool)> = self
            .bindings
            .get(&from)
            .into_iter()
            .flatten()
            .filter(|(def, ..)| pass(def.name))
            .map(|(def, ..)| (def.name, true))
            .collect();
        if !taken.is_empty() {
            self.forwards.insert(from, (to, taken));
        }
        self.element_changed(from, D_PROPS);
        for (def, value) in moved {
            self.set_attr(to, def, value, D_PROPS);
        }
    }

    /// The handler of `key` for events of `kind`.
    pub(crate) fn handler(&self, key: Key, name: &str) -> Option<Handler> {
        self.get(key)?
            .handlers()
            .iter()
            .find(|(known, _)| *known == name)
            .map(|(_, handler)| handler.clone())
    }

    /// The handler named `name` of the element whose node is `id`.
    pub(crate) fn handler_of(&self, id: &str, name: &str) -> Option<Handler> {
        self.handler(self.key_of(id)?, name)
    }

    /// The elements under `key` (it first), in document order.
    pub(crate) fn walk(&self, key: Key, visit: &mut impl FnMut(Key, &El)) {
        let Some(el) = self.get(key) else {
            return;
        };
        visit(key, el);
        for &child in &el.children {
            self.walk(child, visit);
        }
    }

    /// Each field under `root` whose node holds a value, with the user's edits native counted at
    /// its last `change` (`Compiled::edits`).
    pub(crate) fn field_edits(&self, root: Key) -> Vec<(Key, u32)> {
        let mut edits = Vec::new();
        self.walk(root, &mut |key, el| {
            if let Some(compiled) = &el.compiled
                && compiled.value().is_some()
            {
                edits.push((key, compiled.edits().0));
            }
        });
        edits
    }

    /// Keeps `key` from disposal until `release` (a keyed element a region's new run keeps) and
    /// takes it from its parent, which it returns. The parent's children let go of it at `unlist`,
    /// in one pass for all the elements kept from it (one each would scan them each time); till
    /// then disposing the parent passes it by.
    pub(crate) fn keep(&mut self, key: Key) -> Option<Key> {
        let el = self.get_mut(key)?;
        el.flags |= KEPT;
        el.parent.take()
    }

    /// Takes the elements `keep` kept out of the children of the parents it took them from, one
    /// pass per parent. The run that kept them put them nowhere else in those parents (a kept
    /// element's children are not built again).
    pub(crate) fn unlist(&mut self, kept: &[(Key, Option<Key>)]) {
        let mut from: FxHashMap<Key, FxHashSet<Key>> = FxHashMap::default();
        for &(key, parent) in kept {
            if let Some(parent) = parent {
                from.entry(parent).or_default().insert(key);
            }
        }
        for (parent, gone) in from {
            let Some(el) = self.get_mut(parent) else {
                continue;
            };
            #[cfg(test)]
            UNLISTED.with(|scanned| scanned.set(scanned.get() + el.children.len()));
            el.children.retain(|child| !gone.contains(child));
            let watched = watched_region(el);
            if watched {
                self.refill(parent);
            }
            self.content_changed(parent, true);
        }
    }

    pub(crate) fn release(&mut self, key: Key) {
        if let Some(el) = self.get_mut(key) {
            el.flags &= !KEPT;
        }
    }

    /// Detaches `keys` from their parents (one pass per parent) and frees their subtrees.
    /// Returns the owners tied to them and what the freed elements held of the app's, to dispose
    /// and drop outside the arena's borrow. A kept element stays.
    fn dispose_many(&mut self, keys: &[Key]) -> (Vec<reactive::Id>, Vec<AppData>) {
        let unkept: Vec<Key>;
        let keys = if keys
            .iter()
            .any(|key| self.get(*key).is_some_and(|el| el.flags & KEPT != 0))
        {
            unkept = keys
                .iter()
                .copied()
                .filter(|key| self.get(*key).is_none_or(|el| el.flags & KEPT == 0))
                .collect();
            &unkept[..]
        } else {
            keys
        };
        let mut owners = Vec::new();
        let mut dropped = Vec::new();
        // Each parent, with how many of its children went.
        let mut parents: Vec<(Key, usize)> = Vec::new();
        for &key in keys {
            let parent = self.get(key).and_then(|el| el.parent);
            if self.free_subtree(key, &mut owners, &mut dropped)
                && let Some(parent) = parent
            {
                match parents.iter_mut().rev().find(|(at, _)| *at == parent) {
                    Some((_, went)) => *went += 1,
                    None => parents.push((parent, 1)),
                }
            }
        }
        // Looked up in only for a parent some children stay in (detached already, `replace_children`,
        // or each child gone: none).
        let set: Option<FxHashSet<Key>> = (keys.len() > 8
            && parents.iter().any(|&(parent, went)| {
                self.get(parent).is_some_and(|el| el.children.len() != went)
            }))
        .then(|| keys.iter().copied().collect());
        let contains = |key: &Key| match &set {
            Some(set) => set.contains(key),
            None => keys.contains(key),
        };
        for (parent, went) in parents {
            let mut watched = false;
            if let Some(el) = self.get_mut(parent) {
                watched = watched_region(el);
                if el.children.len() == went {
                    // Each went once (freed): what is not alive is what went.
                    let mut children = std::mem::take(&mut el.children);
                    children.retain(|child| self.alive(*child));
                    if let Some(el) = self.get_mut(parent) {
                        el.children = children;
                    }
                } else {
                    el.children.retain(|child| !contains(child));
                }
            }
            if watched {
                self.refill(parent);
            }
            self.content_changed(parent, true);
        }
        (owners, dropped)
    }

    /// Frees `key`'s subtree; whether it was alive.
    fn free_subtree(
        &mut self,
        key: Key,
        owners: &mut Vec<reactive::Id>,
        dropped: &mut Vec<AppData>,
    ) -> bool {
        let Some(slot) = self.slots.get_mut(key.index as usize) else {
            return false;
        };
        if slot.generation != key.generation {
            return false;
        }
        // The element stays in its slot (no key reaches it from here on) and drops there once its
        // children went: only what outlives the walk, and what is the app's, is taken out.
        let Some(el) = slot.el.as_mut() else {
            return false;
        };
        let (flags, kind, owner) = (el.flags, el.kind, el.owner());
        // Children its node held that it no longer does (taken off since the last flush).
        let unlisted = (flags & LIVE != 0 && el.dirty != 0)
            .then(|| {
                el.compiled
                    .as_ref()
                    .map(|compiled| compiled.children.clone())
            })
            .flatten();
        let app_id = el.take_app_id();
        let children = std::mem::take(&mut el.children);
        let mut app = (!el.handlers().is_empty()
            || el
                .attrs()
                .iter()
                .any(|(_, value)| matches!(value, AttrValue::Shared(_))))
        .then(|| AppData {
            _rare: el.rare.take(),
            ..AppData::default()
        });
        slot.generation = slot.generation.wrapping_add(1);
        let site = std::mem::take(&mut slot.site);
        self.free.push(key.index);
        if site != 0 {
            crate::compile::site::gone(site);
        }
        let native = flags & LIVE != 0;
        // The key its node is named by (`take_over`), and what `rerun` told it apart by: no more.
        let mut named = key;
        if flags & INHERITS != 0
            && let Some(origin) = self.inherited.remove(&key)
        {
            named = origin;
            if self.heirs.get(&origin) == Some(&key) {
                self.heirs.remove(&origin);
            }
        }
        let mut handed = false;
        let held = app_id.map(|id| {
            if self.scoped.is_empty() {
                None
            } else {
                self.scoped.remove(&key)
            }
            .unwrap_or(id)
        });
        match &held {
            Some(id) if self.ids.get(id) == Some(&key) => {
                self.ids.remove(id);
                if let Some(at) = self
                    .waiting
                    .iter()
                    .position(|(waiting, heir)| waiting == id && self.alive(*heir))
                {
                    let (id, heir) = self.waiting.remove(at);
                    self.ids.insert(id, heir);
                }
                if native
                    && let Some(compiled) = self.slots[key.index as usize]
                        .el
                        .as_mut()
                        .and_then(|el| el.compiled.take())
                {
                    self.handed.push(Handed {
                        key,
                        id: id.clone(),
                        compiled,
                    });
                    handed = true;
                }
            }
            Some(_) if !self.waiting.is_empty() => {
                self.waiting.retain(|(_, waiting)| *waiting != key)
            }
            _ => {}
        }
        // Its node goes (unless the element holding its id takes it, `settle_ids`), removed where
        // the flush finds the node listing it list it no more, with what it holds (`Dom::settle`):
        // the id a key of its own names it by is kept only when the key no longer gives it.
        if native && !handed {
            if let Some(unlisted) = unlisted {
                self.orphans.extend_from_slice(&unlisted);
            }
            match held {
                Some(id) => {
                    self.lost.insert(key, GoneId::Named(id));
                }
                None if named != key => {
                    self.lost.insert(key, GoneId::Generated(named));
                }
                None => {}
            }
        }
        if flags & LABELLED != 0 {
            self.labelled -= 1;
        }
        if is_title_bar(kind) {
            self.title_bars -= 1;
        }
        if flags & USES_VIEWPORT != 0 {
            self.viewport_users -= 1;
        }
        if flags & BOUND != 0 {
            if let Some(version) = self.versions.remove(&key) {
                self.gone_versions.push(version);
            }
            self.forwards.remove(&key);
            // What they read is the app's: it may be the last hold on it (its binding went first).
            let (bindings, bound_id) = (self.bindings.remove(&key), self.bound_ids.remove(&key));
            if bindings.is_some() || bound_id.is_some() {
                let app = app.get_or_insert_with(AppData::default);
                app._bindings = bindings;
                app._bound_id = bound_id;
            }
        }
        if let Some(owner) = owner {
            owners.push(owner);
        }
        for child in children {
            // Kept by a region's run (`keep`), which places it again: its node goes with this one's
            // unless a list moves it.
            if self.get(child).is_some_and(|child| child.flags & KEPT != 0) {
                self.orphans.push(child);
                continue;
            }
            self.free_subtree(child, owners, dropped);
        }
        // The app's data drops outside the arena's borrow, after its children's (as the elements
        // did); the rest, the core's, here.
        if let Some(app) = app {
            dropped.push(app);
        }
        self.slots[key.index as usize].el = None;
        true
    }
}
