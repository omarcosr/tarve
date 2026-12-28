//! What the elements of one `create!` call site compile to, kept per site and per thread. An
//! element compiles from its kind, style, classes, style layers, attributes, handler names,
//! children (a text's plain text), the font it inherits and the theme: when all are those a kept
//! compile of its site came from, its node is a copy of that one under the element's id (a text
//! whose own text alone differs lays out only that). Whatever else a compile reads (its place among
//! its siblings, the window's size, its parent, a kind's hooks that read further) keeps nothing,
//! and the element compiles as any other.
//!
//! A site is the `Location` of its `create!` (`props::create_at` tracks its caller) and where its
//! tag is written (`view!` passes it: the location of every `create!` a `macro_rules!` expands to
//! is that macro's call). Its first element only leaves its fingerprint in the thread's seen sets
//! (a screen mounting each site once allocates and keeps nothing); from its second on it keeps up
//! to `VARIANTS` compiles, and stops trying after `MISSES` compiles in a row reused none. A thread
//! keeps `TOTAL` compiles at most; a theme change drops them all.
use super::{Font, Fresh, Own, compile_fresh, plain_text, text_content};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::{Content, Kind};
use crate::dom::{Dom, El, ElKind, Key, RICH, SCROLL_AREA, SCROLL_CONTENT};
use crate::elements::{CONTROL, ControlProps, ROVING_GROUP, roves, roving_group};
use crate::style::Style;
use rustc_hash::{FxBuildHasher, FxHashMap};
use std::cell::{Cell, RefCell};
use std::panic::Location;
use std::rc::Rc;
use tarve_native::host::Node as NativeNode;

/// Compiles one site keeps at most (inherited fonts, values a binding wrote).
const VARIANTS: usize = 4;
/// Compiles in a row that reused nothing after which a site stops trying.
const MISSES: u8 = 8;
/// Compiles one thread keeps at most (about 1.3 KB each).
const TOTAL: usize = 512;
/// Bytes of text past which a compile is not kept: what it pins would outweigh what it saves.
const LONG: usize = 1024;
/// Sets of two fingerprints of sites seen (`Sites::seen`): 512 bytes.
const SETS: usize = 128;

thread_local! {
    /// The site of the element the next `Element::new` makes.
    static NEXT: Cell<u32> = const { Cell::new(0) };
    static SITES: RefCell<Sites> = const { RefCell::new(Sites::new()) };
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    /// MEASUREMENT: whether sites are used (`testing::templates`; `TARVE_SITES=0` starts them off).
    static ON: Cell<bool> = Cell::new(std::env::var_os("TARVE_SITES").is_none_or(|on| on != "0"));
}

#[cfg(any(test, feature = "testing"))]
fn on() -> bool {
    ON.with(Cell::get)
}

#[cfg(not(any(test, feature = "testing")))]
fn on() -> bool {
    true
}

/// The sites of a thread: one block, allocating only for sites that made a second element.
struct Sites {
    /// Fingerprints of the sites seen last, two per set, the later in the low half: a site whose
    /// fingerprint is there gets a number (one sharing another's, 1 in 16384, gets one early).
    seen: [u32; SETS],
    /// Site numbers by the address of their location and their tag's place.
    numbers: FxHashMap<(usize, u64), u32>,
    /// By number, from 1.
    states: Vec<State>,
    /// Compiles kept in all sites.
    kept: usize,
    /// The theme they were kept under.
    theme: usize,
}

#[derive(Default)]
struct State {
    kept: Vec<Kept>,
    /// Its elements alive (counted as `number` names them): with the last go the compiles it kept.
    live: u32,
    /// Compiles in a row that reused nothing.
    misses: u8,
    /// It compiled an element: the next one may keep what it compiles to (the first may be a site
    /// seen once whose fingerprint another shares).
    compiled: bool,
    /// It stopped trying.
    off: bool,
}

impl Sites {
    const fn new() -> Self {
        Self {
            seen: [0; SETS],
            numbers: FxHashMap::with_hasher(FxBuildHasher),
            states: Vec::new(),
            kept: 0,
            theme: 0,
        }
    }

    /// The number of the site at `address` and `place` (0 while its fingerprint is not in its set:
    /// it goes in, and the older of the two goes).
    fn number(&mut self, address: usize, place: u64) -> u32 {
        let hash = ((address >> 3) as u64 ^ place).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let set = &mut self.seen[(hash >> (64 - SETS.trailing_zeros())) as usize];
        let print = ((hash >> 32) as u32 & 0xFFFF) | 1;
        if *set & 0xFFFF != print {
            let known = *set >> 16 == print;
            *set = (*set << 16) | print;
            if !known {
                return 0;
            }
        }
        let number = match self.numbers.get(&(address, place)) {
            Some(&number) => number,
            None => {
                self.states.push(State::default());
                let number = u32::try_from(self.states.len()).expect("sites fit in u32");
                self.numbers.insert((address, place), number);
                number
            }
        };
        // The element it names is made next (`take_next`).
        self.states[number as usize - 1].live += 1;
        number
    }

    /// `site`'s state (none for a number given before `reset`).
    fn state(&mut self, site: u32) -> Option<&mut State> {
        self.states.get_mut((site as usize).wrapping_sub(1))
    }

    /// Drops every kept compile: they were kept under another theme.
    fn retheme(&mut self, theme: usize) {
        for state in &mut self.states {
            GONE.with(|gone| gone.borrow_mut().append(&mut state.kept));
            state.misses = 0;
        }
        self.kept = 0;
        self.theme = theme;
    }

    /// `site` reused nothing: whether what it compiled may be kept (it stops trying after
    /// `MISSES` in a row, dropping what it kept).
    fn missed(&mut self, site: u32) -> bool {
        let total = self.kept;
        let Some(state) = self.state(site) else {
            return false;
        };
        state.misses = state.misses.saturating_add(1);
        if state.misses >= MISSES {
            state.off = true;
            let dropped = state.kept.len();
            GONE.with(|gone| gone.borrow_mut().append(&mut state.kept));
            self.kept -= dropped;
            return false;
        }
        state.kept.len() < VARIANTS && total < TOTAL
    }

    /// An element `site` named went, or was never made: with its last go the compiles it kept.
    fn gone(&mut self, site: u32) {
        let Some(state) = self.state(site) else {
            return;
        };
        state.live = state.live.saturating_sub(1);
        if state.live != 0 || state.kept.is_empty() {
            return;
        }
        let dropped = state.kept.len();
        GONE.with(|gone| gone.borrow_mut().append(&mut state.kept));
        self.kept -= dropped;
    }
}

thread_local! {
    /// Compiles no site keeps any more, dropped outside the arena's borrow (`drop_gone`): what they
    /// hold is app data, as an element's props are.
    static GONE: RefCell<Vec<Kept>> = const { RefCell::new(Vec::new()) };
}

/// An element `site` named went: with its last go the compiles it kept.
pub(crate) fn gone(site: u32) {
    SITES.with(|sites| sites.borrow_mut().gone(site));
}

/// Every kept compile goes: a new app starts (`Dom::reset`).
pub(crate) fn release_all() {
    SITES.with(|sites| {
        let mut sites = sites.borrow_mut();
        for state in &mut sites.states {
            GONE.with(|gone| gone.borrow_mut().append(&mut state.kept));
            state.misses = 0;
        }
        sites.kept = 0;
    });
}

/// Drops the compiles sites let go of; outside the arena's borrow.
pub(crate) fn drop_gone() {
    let gone = GONE.with(|gone| std::mem::take(&mut *gone.borrow_mut()));
    drop(gone);
}

/// The next element made is the site's at `location` and `place`.
#[inline(never)]
pub(crate) fn next(location: &'static Location<'static>, place: u64) {
    if !on() {
        return;
    }
    #[cfg(any(test, feature = "testing"))]
    LOG.with(|log| {
        if let Some(log) = log.borrow_mut().as_mut() {
            log.push((location, place));
        }
    });
    NEXT.with(|next| {
        let number = SITES.with(|sites| {
            let mut sites = sites.borrow_mut();
            // A site named for an element another `create!` came before: that element is never made.
            if next.get() != 0 {
                sites.gone(next.get());
            }
            sites.number(std::ptr::from_ref(location) as usize, place)
        });
        next.set(number);
    });
}

/// The site of the element being made (none past it).
pub(crate) fn take_next() -> u32 {
    NEXT.with(|next| next.replace(0))
}

/// MEASUREMENT: uses sites on this thread, or not.
#[cfg(any(test, feature = "testing"))]
pub(crate) fn set_on(on: bool) {
    ON.with(|cell| cell.set(on));
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    static LOG: RefCell<Option<Vec<(&'static Location<'static>, u64)>>> = const { RefCell::new(None) };
}

/// TEST: records the locations `create!` calls name from now (`true`), or stops and gives them.
#[cfg(any(test, feature = "testing"))]
pub(crate) fn log(on: bool) -> Vec<(&'static Location<'static>, u64)> {
    LOG.with(|log| std::mem::replace(&mut *log.borrow_mut(), on.then(Vec::new)).unwrap_or_default())
}

/// MEASUREMENT: forgets every site of this thread.
#[cfg(any(test, feature = "testing"))]
pub(crate) fn reset() {
    let sites = SITES.with(|sites| std::mem::replace(&mut *sites.borrow_mut(), Sites::new()));
    drop(sites);
}

/// MEASUREMENT: `n` lookups of a site as `create!` makes them: of one site, or of `n` sites each
/// seen once (`distinct`).
#[cfg(any(test, feature = "testing"))]
pub(crate) fn lookups(n: u64, distinct: bool) {
    let location = Location::caller();
    for i in 0..n {
        next(location, if distinct { i + 1 } else { 0 });
        std::hint::black_box(take_next());
    }
}

/// TEST: compiles kept on this thread, and the sites that stopped trying.
#[cfg(any(test, feature = "testing"))]
pub(crate) fn counts() -> (usize, usize) {
    SITES.with(|sites| {
        let sites = sites.borrow();
        (
            sites.kept,
            sites.states.iter().filter(|state| state.off).count(),
        )
    })
}

/// One compile kept: what it came from, what it gave.
struct Kept {
    kind: &'static Kind,
    style: Style,
    classes: Option<Style>,
    under: Option<Style>,
    over: Option<Style>,
    attrs: Vec<(&'static AttrDef, AttrValue)>,
    handlers: Vec<&'static str>,
    children: usize,
    /// A text's plain text.
    text: Option<String>,
    font: Rc<Font>,
    /// Its node, without an id.
    node: NativeNode,
    /// Its resolved style, which its text lays out in.
    resolved: Style,
    own_font: Rc<Font>,
    native: &'static str,
    content: Content,
    labelled: bool,
}

impl Kept {
    fn compiles(&self, el: &El, kind: &'static Kind, font: &Rc<Font>) -> bool {
        let relabels = relabels(kind);
        std::ptr::eq(self.kind, kind)
            && el.flags & (RICH | SCROLL_AREA | SCROLL_CONTENT) == 0
            && self.children == el.children.len()
            && self.style == el.style
            && self.classes.as_ref() == el.classes().map(|classes| &classes.style)
            && self.under.as_ref() == el.layers().and_then(|layers| layers.under.as_ref())
            && self.over.as_ref() == el.layers().and_then(|layers| layers.over.as_ref())
            && self.attrs.len() == el.attrs().len()
            && self
                .attrs
                .iter()
                .zip(el.attrs())
                .all(|((def, value), (el_def, el_value))| {
                    std::ptr::eq(*def, *el_def)
                        && (value == el_value
                            || (relabels
                                && std::ptr::eq(*def, &CONTROL)
                                && same_but_row(value, el_value)))
                })
            && self.handlers.len() == el.handlers().len()
            && self
                .handlers
                .iter()
                .zip(el.handlers())
                .all(|(name, (el_name, _))| name == el_name)
            && (Rc::ptr_eq(&self.font, font) || *self.font == **font)
    }
}

/// Whether a kept compile of `kind` takes what each element says of itself (`relabel`): no hook of
/// it can read or write its control, and no label comes from its children.
fn relabels(kind: &Kind) -> bool {
    kind.prepare.is_none() && kind.resolve.is_none() && kind.finish.is_none() && !kind.composed
}

/// Whether two controls compile alike but for what each row says of itself: its label and whether
/// it is checked, selected or expanded, which `relabel` writes. Its role stays compared: it rings
/// its focus (an OTP slot's) and makes it rove.
fn same_but_row(a: &AttrValue, b: &AttrValue) -> bool {
    let (Some(a), Some(b)) = (a.get::<ControlProps>(), b.get::<ControlProps>()) else {
        return false;
    };
    let ControlProps {
        role,
        label: _,
        checked: _,
        selected: _,
        expanded: _,
        group,
        orientation,
        value,
        min,
        max,
        step,
        required,
        description,
        sort_direction,
        multiselectable,
    } = a;
    *role == b.role
        && *group == b.group
        && *orientation == b.orientation
        && *value == b.value
        && *min == b.min
        && *max == b.max
        && *step == b.step
        && *required == b.required
        && *description == b.description
        && *sort_direction == b.sort_direction
        && *multiselectable == b.multiselectable
}

/// Whether `el` says which row it is: a control of its own, or a roving group it joins (`roves`),
/// in one look at its attributes.
fn names_itself(el: &El) -> bool {
    let mut group = None;
    for (def, value) in el.attrs() {
        if std::ptr::eq(*def, &CONTROL) {
            return true;
        }
        if group.is_none() && def.name == ROVING_GROUP.name {
            group = Some(value.as_bool());
        }
    }
    group == Some(true)
}

/// Writes `key`'s own control and roving group into a kept node of its site, as compiling it
/// writes them (its control's attribute, then `roving_group`); a control the kept node was
/// compiled with (`kept`, the same value) is there already, but for the group it joined.
fn relabel(dom: &Dom, key: Key, node: &mut NativeNode, kept: Option<&AttrValue>) {
    let Some(el) = dom.get(key) else {
        return;
    };
    if !node.extra().roving_group.is_empty() {
        node.extra_mut().roving_group.clear();
    }
    let mut same = None;
    for (def, value) in el.attrs() {
        if std::ptr::eq(*def, &CONTROL) {
            if kept == Some(value) {
                same = Some(value);
            } else {
                (def.apply)(value, node);
            }
        }
    }
    roving_group(dom, key, node);
    if let Some(value) = same
        && node.extra().roving_group.is_empty()
        && roves(el)
    {
        (CONTROL.apply)(value, node);
    }
}

/// Whether `key`'s text, through fragments, is plain and is `text` (`None`: not plain).
fn same_text(dom: &Dom, key: Key, text: &str) -> Option<bool> {
    fn walk(dom: &Dom, key: Key, text: &str, at: &mut usize, same: &mut bool) -> Option<()> {
        for &child in &dom.get(key)?.children {
            let Some(child_el) = dom.get(child) else {
                continue;
            };
            match child_el.kind {
                ElKind::Text => {
                    if *same && text[*at..].starts_with(&*child_el.text) {
                        *at += child_el.text.len();
                    } else {
                        *same = false;
                    }
                }
                ElKind::Fragment(_) => walk(dom, child, text, at, same)?,
                ElKind::Element(_) => return None,
            }
        }
        Some(())
    }
    let (mut at, mut same) = (0, true);
    walk(dom, key, text, &mut at, &mut same)?;
    Some(same && at == text.len())
}

/// `key`'s own node compiled (`compile_own`, for an element a site named): a kept compile of its
/// site when it compiles from the same, else compiled (and kept when nothing else could change it).
pub(crate) fn compile(
    dom: &mut Dom,
    key: Key,
    font: &Rc<Font>,
    position: Option<(usize, usize)>,
) -> Option<Own> {
    let site = dom.site(key);
    if !on() {
        return compile_fresh(dom, key, font, position, None);
    }
    let theme = std::ptr::from_ref(dom.theme) as usize;
    let general = SITES.with(|sites| {
        let mut sites = sites.borrow_mut();
        if sites.theme != theme {
            sites.retheme(theme);
        }
        let Some(state) = sites.state(site) else {
            return true;
        };
        let first = !std::mem::replace(&mut state.compiled, true);
        state.off || first
    });
    if general {
        return compile_fresh(dom, key, font, position, None);
    }
    if let Some(own) = reuse(dom, key, site, font) {
        SITES.with(|sites| {
            if let Some(state) = sites.borrow_mut().state(site) {
                state.misses = 0;
            }
        });
        #[cfg(any(debug_assertions, feature = "testing"))]
        if checking() {
            check(dom, key, font, position, &own);
        }
        return Some(own);
    }
    let mut fresh = Fresh::new();
    let own = compile_fresh(dom, key, font, position, Some(&mut fresh))?;
    if SITES.with(|sites| sites.borrow_mut().missed(site)) {
        keep(dom, key, site, font, &own, fresh);
    }
    Some(own)
}

/// What a kept compile gives `key`, a copy: whole, or with its text laid out again.
fn reuse(dom: &mut Dom, key: Key, site: u32, font: &Rc<Font>) -> Option<Own> {
    if dom.root == Some(key) {
        return None;
    }
    let (mut node, own_font, native, content, labelled, relaid, relabeled) =
        SITES.with(|sites| {
            let sites = sites.borrow();
            let el = dom.get(key)?;
            let kind = el.element_kind()?;
            let found = sites
                .states
                .get((site as usize).wrapping_sub(1))?
                .kept
                .iter()
                .find(|kept| kept.compiles(el, kind, font))?;
            // Of the kind the element resolves to now, which it was compiled to before (else
            // `compile_own` compiles it as it was and sends the tree anew).
            let now = super::resolved(dom, el, kind);
            if (found.native, found.content) != now
                || el
                    .compiled
                    .as_ref()
                    .is_some_and(|compiled| (compiled.native, compiled.content) != now)
            {
                return None;
            }
            let relaid = match &found.text {
                Some(text) if !same_text(dom, key, text)? => Some(found.resolved.clone()),
                _ => None,
            };
            let relabeled = relabels(kind) && names_itself(el);
            // The kept node holds the control it was compiled with: the same value is written already.
            let kept_control = if relabeled {
                found
                    .attrs
                    .iter()
                    .find(|(def, _)| std::ptr::eq(*def, &CONTROL))
                    .map(|(_, value)| value.clone())
            } else {
                None
            };
            Some((
                found.node.clone(),
                found.own_font.clone(),
                found.native,
                found.content,
                found.labelled,
                relaid,
                relabeled.then_some(kept_control),
            ))
        })?;
    if let Some(kept_control) = relabeled {
        relabel(dom, key, &mut node, kept_control.as_ref());
    }
    if let Some(resolved) = relaid {
        let laid = text_content(dom, key, native, &resolved);
        if !laid.runs.is_empty() || !laid.objects.is_empty() || laid.uses != 0 {
            return None;
        }
        node.text = laid.text;
    }
    dom.compiled += 1;
    #[cfg(test)]
    REUSED.with(|reused| reused.set(reused.get() + 1));
    dom.set_labelled(key, labelled);
    node.id = dom.wire_id(key);
    Some(Own {
        node,
        font: own_font,
        native,
        content,
        uses: 0,
        runs: Vec::new(),
        objects: Vec::new(),
        finished: None,
    })
}

#[cfg(test)]
thread_local! {
    /// Compiles a kept one gave: work, not time.
    static REUSED: Cell<usize> = const { Cell::new(0) };
}

/// Whether each reused node is checked against compiling the element (`TARVE_SITE_CHECK=1`; on in
/// the crate's tests unless `0`).
#[cfg(any(debug_assertions, feature = "testing"))]
pub(super) fn checking() -> bool {
    thread_local! {
        static CHECKING: bool = match std::env::var("TARVE_SITE_CHECK") {
            Ok(value) => value != "0",
            Err(_) => cfg!(test),
        };
    }
    CHECKING.with(|checking| *checking)
}

/// Panics unless compiling `key` gives what `reused` holds.
#[cfg(any(debug_assertions, feature = "testing"))]
fn check(dom: &mut Dom, key: Key, font: &Rc<Font>, position: Option<(usize, usize)>, reused: &Own) {
    let labelled = |dom: &Dom| {
        dom.get(key)
            .is_some_and(|el| el.flags & crate::dom::LABELLED != 0)
    };
    let (compiled, kept_labelled) = (dom.compiled, labelled(dom));
    let now = dom
        .get(key)
        .and_then(|el| Some(super::resolved(dom, el, el.element_kind()?)));
    let fresh = compile_fresh(dom, key, font, position, None);
    dom.compiled = compiled;
    let name = dom
        .get(key)
        .and_then(El::element_kind)
        .map_or("?", |kind| kind.name);
    let Some(fresh) = fresh else {
        panic!("tarve: <{name}> reused a kept compile but compiles to nothing");
    };
    assert_eq!(
        reused.node.id, fresh.node.id,
        "tarve: <{name}>'s kept compile has another id than compiling it"
    );
    assert_eq!(
        Some((reused.native, reused.content)),
        now,
        "tarve: <{name}>'s kept compile is of another kind than it resolves to"
    );
    let same = fresh.node == reused.node
        && *fresh.font == *reused.font
        && fresh.native == reused.native
        && fresh.content == reused.content
        && fresh.uses == 0
        && fresh.runs.is_empty()
        && fresh.objects.is_empty()
        && labelled(dom) == kept_labelled;
    assert!(
        same,
        "tarve: <{name}>'s kept compile differs from compiling it\nkept:     {:?}\ncompiled: {:?}",
        reused.node, fresh.node
    );
    CHECKED.with(|checked| checked.0.set(checked.0.get() + 1));
}

/// Reused nodes `check` found equal to their compile on this thread, told when the thread ends
/// if `TARVE_SITE_CHECK` asked for checks.
#[cfg(any(debug_assertions, feature = "testing"))]
struct Checked(Cell<usize>);

#[cfg(any(debug_assertions, feature = "testing"))]
impl Drop for Checked {
    fn drop(&mut self) {
        if self.0.get() > 0 && std::env::var_os("TARVE_SITE_CHECK").is_some() {
            eprintln!(
                "tarve sites: {} reused nodes checked against compiling them",
                self.0.get()
            );
        }
    }
}

#[cfg(any(debug_assertions, feature = "testing"))]
thread_local! {
    static CHECKED: Checked = const { Checked(Cell::new(0)) };
}

/// Keeps what `key` compiled to as its site's, when nothing but what `Kept::compiles` compares
/// made it.
fn keep(dom: &Dom, key: Key, site: u32, font: &Rc<Font>, own: &Own, fresh: Fresh) {
    if fresh.context
        || own.uses != 0
        || !own.runs.is_empty()
        || !own.objects.is_empty()
        || dom.root == Some(key)
    {
        return;
    }
    let Some(el) = dom.get(key) else {
        return;
    };
    let Some(kind) = el.element_kind() else {
        return;
    };
    // Compiled as the kind it had while it resolves to another (sent anew, compiled again).
    if (own.native, own.content) != super::resolved(dom, el, kind) {
        return;
    }
    let hooks = kind.prepare.is_some() || kind.finish.is_some() || kind.resolve.is_some();
    if kind.anonymous || kind.arrange.is_some() || (hooks && !kind.pure) {
        return;
    }
    // What a kept compile holds of an image's bytes or a long text stays pinned while it is kept.
    let long_attr = el
        .attrs()
        .iter()
        .any(|(_, value)| matches!(value, AttrValue::Text(text) if text.len() > LONG));
    if crate::components::image::heavy_source(el, LONG) || long_attr || own.node.text.len() > LONG {
        return;
    }
    // A block that may scroll settles into a scroll area around its content as it compiles.
    if el.flags & (RICH | SCROLL_AREA | SCROLL_CONTENT) != 0
        || (kind.scroll_box.is_some() && crate::elements::scroll_area::writes_overflow(el))
    {
        return;
    }
    // A roving member's node names its group: only a kind `relabel` writes it into keeps it.
    if roves(el) && !relabels(kind) {
        return;
    }
    // A composed Button's label is the text under it; a Label's too.
    let composed = kind.composed && own.native == "pressable";
    if composed || (kind.text_label && own.content != Content::Text) {
        return;
    }
    let text = match own.content {
        Content::Text => {
            let mut plain = String::new();
            if !plain_text(dom, key, &mut plain) {
                return;
            }
            Some(plain)
        }
        _ => None,
    };
    let mut node = own.node.clone();
    node.id = String::new();
    let kept = Kept {
        kind,
        style: el.style.clone(),
        classes: el.classes().map(|classes| classes.style.clone()),
        under: el.layers().and_then(|layers| layers.under.clone()),
        over: el.layers().and_then(|layers| layers.over.clone()),
        attrs: el.attrs().to_vec(),
        handlers: el.handlers().iter().map(|(name, _)| *name).collect(),
        children: el.children.len(),
        text,
        font: font.clone(),
        node,
        resolved: fresh.style,
        own_font: own.font.clone(),
        native: own.native,
        content: own.content,
        labelled: kind.text_label,
    };
    SITES.with(|sites| {
        let mut sites = sites.borrow_mut();
        if let Some(state) = sites.state(site) {
            state.kept.push(kept);
            sites.kept += 1;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{
        Location, MISSES, REUSED, SITES, Sites, TOTAL, VARIANTS, counts, log, lookups, next, reset,
        set_on, take_next,
    };
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::Value;
    use std::cell::Cell;
    use std::rc::Rc;

    /// A document without native ids (an app's own numbering), its roving groups' included.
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

    fn label(i: u32) -> String {
        format!("Record {i}: native layout and text")
    }

    /// bench/rust-native/tarve's screen, smaller: rows of a text and a button, row 1's text
    /// reading `tick`, under `dark`'s theme; and a column of Buttons, fixed texts and bound ones.
    fn screen(tick: Signal<u32>, dark: Signal<bool>, rows: Signal<Vec<u32>>) -> impl View {
        let theme = move || {
            if dark.get() {
                ThemeChoice::DARK
            } else {
                ThemeChoice::LIGHT
            }
        };
        view! {
            <Window title="bench" width={1024} height={760} theme={theme}>
                <Column flex={1} style={{ background: "#ffffff" }}>
                    <Row style={{ height: 48, shrink: 0 }}>
                        <Button style={{ width: 120, height: 32 }} onClick={move |_| tick.update(|t| *t += 1)}>"Update"</Button>
                        <Button variant="ghost">"Ghost"</Button>
                        <Button><Text>"composed"</Text></Button>
                    </Row>
                    <Scroll id="list" flex={1}><Column>
                        <For each={move || rows.get()} key={|i: &u32| *i}>{move |i: u32| match i {
                            1 => view! {
                                <Row style={{ width: "100%", height: 36, shrink: 0 }} gap={12}>
                                    <Text style={{ flex: 1 }}>{move || match tick.get() { 0 => label(1), t => format!("{} {t}", label(1)) }}</Text>
                                    <Button size="sm">"Open"</Button>
                                </Row>
                            }.into_node(),
                            _ => view! {
                                <Row style={{ width: "100%", height: 36, shrink: 0 }} gap={12}><Text style={{ flex: 1 }}>{label(i)}</Text><Button size="sm">"Open"</Button></Row>
                            }.into_node(),
                        }}</For>
                    </Column></Scroll>
                    <Column>{(0..6).map(|i| view! { <Row><Text>"a"</Text><Text style={{ odd: { padding: 2 } }}>"b"</Text><Text>{move || tick.get() + i}</Text><p>"para "<b>"bold"</b></p><li>"item"</li><div onClick={|_| ()}>"press"</div></Row> }).collect::<Vec<_>>()}</Column>
                </Column>
            </Window>
        }
    }

    type Signals = (Signal<u32>, Signal<bool>, Signal<Vec<u32>>);

    /// The screen's documents, ids aside, after each step: built, the tick moved, rows replaced
    /// and reordered, the dark theme, the tick again; and the compiles kept ones gave.
    fn steps(on: bool) -> (Vec<Value>, usize) {
        set_on(on);
        REUSED.with(|reused| reused.set(0));
        let slot: Rc<Cell<Option<Signals>>> = Rc::default();
        let shared = slot.clone();
        let mut app = Headless::new(
            move || {
                let signals = (
                    signal(0u32),
                    signal(false),
                    signal((0..40).collect::<Vec<u32>>()),
                );
                shared.set(Some(signals));
                screen(signals.0, signals.1, signals.2)
            },
            None,
        );
        let (tick, dark, rows) = slot.get().expect("the view ran");
        let mut documents = Vec::new();
        let mut step = |app: &mut Headless| {
            app.advance(std::time::Duration::ZERO);
            let mut document = app.document();
            strip(&mut document);
            documents.push(document);
        };
        step(&mut app);
        tick.set(3);
        step(&mut app);
        rows.set((20..70).rev().collect());
        step(&mut app);
        dark.set(true);
        step(&mut app);
        tick.set(4);
        rows.set((0..30).collect());
        step(&mut app);
        drop(app);
        let reused = REUSED.with(Cell::get);
        set_on(true);
        (documents, reused)
    }

    /// Kept compiles give what compiling gives, through updates, reorders and a theme change (each
    /// reused node checked against compiling it, too).
    #[test]
    fn kept_compiles_are_what_compiling_gives() {
        let (general, none) = steps(false);
        let (kept, reused) = steps(true);
        assert_eq!(none, 0);
        assert!(reused > 200, "kept compiles gave {reused}");
        for (at, (general, kept)) in general.iter().zip(&kept).enumerate() {
            assert_eq!(general, kept, "step {at}");
        }
    }

    /// Each tag is a site of its own, on one line too; a loop's tag is one site.
    #[test]
    fn a_site_is_its_tag() {
        let logged = Rc::new(std::cell::RefCell::new(Vec::new()));
        let shared = logged.clone();
        let _app = Headless::new(
            move || {
                log(true);
                let view = view! { <Row><Text>"a"</Text><Text>"b"</Text>{(0..3).map(|_| view! { <Text>"c"</Text> }).collect::<Vec<_>>()}</Row> };
                *shared.borrow_mut() = log(false);
                view
            },
            None,
        );
        let sites: Vec<(u32, u32, u64)> = logged
            .borrow()
            .iter()
            .map(|(at, place)| (at.line(), at.column(), *place))
            .collect();
        assert_eq!(sites.len(), 6, "{sites:?}");
        assert_eq!(sites[0].0, sites[1].0);
        assert!(
            sites[0] != sites[1] && sites[1] != sites[2] && sites[0] != sites[2],
            "{sites:?}"
        );
        assert!(
            sites[3] == sites[4] && sites[4] == sites[5] && sites[3] != sites[2],
            "{sites:?}"
        );
    }

    /// A site whose elements always differ stops trying and keeps nothing; one mounted once keeps
    /// nothing either.
    #[test]
    fn a_site_whose_rows_differ_stops_trying() {
        let (kept, off) = counts();
        let _app = Headless::new(
            || view! { <Column><Text>"once"</Text>{(0..40).map(|i| view! { <Text style={{ padding: i as f64 }}>"row"</Text> }).collect::<Vec<_>>()}</Column> },
            None,
        );
        let (now_kept, now_off) = counts();
        assert_eq!(now_off, off + 1);
        assert_eq!(now_kept, kept);
        const { assert!(VARIANTS < MISSES as usize && VARIANTS < TOTAL) };
    }

    /// A site named for an element that another `create!` came before (a component whose own
    /// elements are its children's) counts no element alive: the compiles it keeps go with the
    /// last of its elements.
    #[test]
    fn a_site_passed_over_counts_no_element() {
        reset();
        let (wrapper, inner) = (Location::caller(), Location::caller());
        let live = |location: &'static Location<'static>| {
            SITES.with(|sites| {
                let sites = sites.borrow();
                sites
                    .numbers
                    .get(&(std::ptr::from_ref(location) as usize, 0))
                    .map(|&number| sites.states[number as usize - 1].live)
            })
        };
        for _ in 0..3 {
            next(wrapper, 0);
            next(inner, 0);
            take_next();
        }
        assert_eq!(live(wrapper), Some(0), "the wrapper made no element");
        assert_eq!(
            live(inner),
            Some(2),
            "the inner site's elements from its second on"
        );
        reset();
    }

    /// Sites seen once allocate nothing and number none (but for a shared fingerprint, 1 in
    /// 16384); a thread's sites are one block of about 512 bytes until a site repeats.
    #[test]
    fn sites_seen_once_allocate_nothing() {
        reset();
        lookups(4000, true);
        let numbered = SITES.with(|sites| sites.borrow().states.len());
        assert!(
            numbered <= 3,
            "{numbered} of 4000 sites seen once got a number"
        );
        let size = size_of::<std::cell::RefCell<Sites>>();
        assert!(size <= 600, "a thread's sites take {size} bytes");
        reset();
    }

    /// Rows whose control says which row they are (a tree's items, a table's clickable rows) reuse
    /// a kept compile with their own control and group written in, under another tree too; a row
    /// whose style its selection changes compiles from that style (each reused node checked against
    /// compiling it, its group included).
    #[test]
    fn rows_with_their_own_control_reuse_a_kept_compile() {
        use crate::elements::ControlProps;
        let run = |on: bool| {
            set_on(on);
            REUSED.with(|reused| reused.set(0));
            let mut app = Headless::new(
                || {
                    let tree = |name: &str| {
                        view! {
                            <Column control={ControlProps::new("tree").label(name.to_string())}>
                                {(0..20).map(|i| {
                                    let mut control = ControlProps::new("treeitem").label(format!("Item {i}")).selected(i % 3 == 0);
                                    control.expanded = Some(i % 2 == 0);
                                    let background = if i % 3 == 0 { "#eeeeee" } else { "#00000000" };
                                    view! { <Pressable control={control} style={{ background: background }} onClick={|_| ()}><Text>{format!("Item {i}")}</Text></Pressable> }
                                }).collect::<Vec<_>>()}
                            </Column>
                        }
                    };
                    view! { <Column>{tree("a")}{tree("b")}</Column> }
                },
                None,
            );
            let mut document = app.document();
            strip(&mut document);
            set_on(true);
            (document, REUSED.with(Cell::get))
        };
        let (general, none) = run(false);
        let (kept, reused) = run(true);
        assert_eq!(none, 0);
        assert!(reused > 60, "kept compiles gave {reused}");
        assert_eq!(general, kept);
    }
}
