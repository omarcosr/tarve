//! How a press or key changes a multiselectable collection's selection, as native list, tree and
//! grid controls do (packages/core/src/collection-selection.ts): TreeView's and DataGrid's. And
//! what list components hold their items in (`Collection`).
use crate::event::PointerDetails;
use crate::props::markers::{FromComputed, FromSignal, Plain, Reactive};
use crate::props::{IntoProp, Prop, PropRead, present};
use crate::reactive::{Computed, Signal};
use std::rc::Rc;

/// The items of a list prop (a For's `each`, a List's or VirtualList's `items`, a Table's `data`, a
/// TreeView's `nodes`, a DataGrid's `rows`): fixed, or read in place from a signal or computed
/// holding them (a dependency of what reads them), never copied.
pub enum Collection<T: 'static> {
    Fixed(Rc<Vec<T>>),
    Signal(Signal<Vec<T>>),
    Computed(Computed<Vec<T>>),
    /// A closure giving them, shared: empty while it reads a prop left out (`Prop::maybe`).
    Shared(Rc<dyn Fn() -> Rc<Vec<T>>>),
}

impl<T> Clone for Collection<T> {
    fn clone(&self) -> Self {
        match self {
            Self::Fixed(items) => Self::Fixed(items.clone()),
            Self::Signal(items) => Self::Signal(*items),
            Self::Computed(items) => Self::Computed(*items),
            Self::Shared(read) => Self::Shared(read.clone()),
        }
    }
}

impl<T> Default for Collection<T> {
    fn default() -> Self {
        Self::Fixed(Rc::new(Vec::new()))
    }
}

/// The items as one read gives them (`Collection::read`): owned when nothing else holds them (what a
/// closure gave), fixed, or held: a signal's or computed's, borrowed from it while read, so what
/// reads them writes to no signal before it lets them go.
pub(crate) enum Read<'a, T> {
    Owned(Vec<T>),
    Fixed(&'a [T]),
    Held(&'a [T]),
}

impl<T> Collection<T> {
    /// Reads the items (tracked by the running computation when they can change).
    pub fn with<O>(&self, f: impl FnOnce(&[T]) -> O) -> O {
        match self {
            Self::Fixed(items) => f(items),
            Self::Signal(items) => items.with(|items| f(items)),
            Self::Computed(items) => items.with(|items| f(items)),
            Self::Shared(read) => f(&present(&**read).unwrap_or_default()),
        }
    }

    /// Reads the items as `with` does, owned when a closure gave a vector nothing else holds: a list
    /// building a row of an item takes it then instead of a clone.
    pub(crate) fn read<O>(&self, f: impl FnOnce(Read<'_, T>) -> O) -> O {
        match self {
            Self::Fixed(items) => f(Read::Fixed(items)),
            Self::Signal(items) => items.with(|items| f(Read::Held(items))),
            Self::Computed(items) => items.with(|items| f(Read::Held(items))),
            Self::Shared(read) => match Rc::try_unwrap(present(&**read).unwrap_or_default()) {
                Ok(items) => f(Read::Owned(items)),
                Err(items) => f(Read::Fixed(&items)),
            },
        }
    }

    /// The items, owned: what a closure gave, else a clone (tracked as `with`).
    pub(crate) fn get(&self) -> Vec<T>
    where
        T: Clone,
    {
        self.read(|items| match items {
            Read::Owned(items) => items,
            Read::Fixed(items) | Read::Held(items) => items.to_vec(),
        })
    }
    /// Whether the items are given: not while a closure reads a prop left out (`Prop::maybe`), as a
    /// List then shows its children (tracked as `with`).
    pub(crate) fn given(&self) -> bool {
        match self {
            Self::Shared(read) => present(&**read).is_some(),
            _ => true,
        }
    }

    /// Whether reading them again can give others (a signal's, a computed's, a closure's).
    pub(crate) fn is_dynamic(&self) -> bool {
        !matches!(self, Self::Fixed(_))
    }
}

/// What a list prop takes: a `Vec` or an array, an `Rc<Vec<T>>`, a signal or computed holding a
/// `Vec` (read in place), a closure (or any reactive prop) giving a `Vec` or an `Rc<Vec<T>>`, or a
/// `Prop<Vec<T>>`.
pub trait IntoCollection<T, M> {
    fn into_collection(self) -> Collection<T>;
}

impl<T> IntoCollection<T, Plain> for Rc<Vec<T>> {
    fn into_collection(self) -> Collection<T> {
        Collection::Fixed(self)
    }
}

/// A prop already made (a composite passing its own on), read through: a closure's vector each run.
impl<T: Clone + 'static> IntoCollection<T, Plain> for Prop<Vec<T>> {
    fn into_collection(self) -> Collection<T> {
        match self {
            Prop::Static(items) => Collection::Fixed(Rc::new(items)),
            Prop::Dynamic(read) => Collection::Shared(Rc::new(move || Rc::new(read()))),
        }
    }
}

impl<T> IntoCollection<T, FromSignal> for Signal<Vec<T>> {
    fn into_collection(self) -> Collection<T> {
        Collection::Signal(self)
    }
}

impl<T> IntoCollection<T, FromComputed> for Computed<Vec<T>> {
    fn into_collection(self) -> Collection<T> {
        Collection::Computed(self)
    }
}

/// A `Vec`, a closure giving a `Vec` or an `Rc<Vec<T>>`, or anything reading as one (none while left
/// out).
impl<T, P: IntoProp<Prop<Rc<Vec<T>>>>> IntoCollection<T, Reactive> for P {
    fn into_collection(self) -> Collection<T> {
        match self.into_prop() {
            Prop::Static(items) => Collection::Fixed(items),
            Prop::Dynamic(read) => Collection::Shared(read),
        }
    }
}

impl<T> IntoProp<Prop<Rc<Vec<T>>>> for Vec<T> {
    fn into_prop(self) -> Prop<Rc<Vec<T>>> {
        Prop::Static(Rc::new(self))
    }
}

/// An array literal (`items={["a", "b"]}`), alone or inside a wrapper converting through `IntoProp`.
impl<T, const N: usize> IntoProp<Prop<Rc<Vec<T>>>> for [T; N] {
    fn into_prop(self) -> Prop<Rc<Vec<T>>> {
        Prop::Static(Rc::new(self.into()))
    }
}

impl<T> crate::props::IntoPropValue<Rc<Vec<T>>> for Vec<T> {
    fn into_prop_value(self) -> Rc<Vec<T>> {
        Rc::new(self)
    }
}

/// A closure giving a `Vec` where a list is taken (`items={move || rows.get()}`).
impl<T> PropRead<Rc<Vec<T>>> for Vec<T> {
    fn read_as(self) -> Rc<Vec<T>> {
        Rc::new(self)
    }
}

/// What a press or key does to the selection: the item alone (`Replace`), the item in or out
/// (`Toggle`), the items from the anchor to it instead of the selection (`Extend`) or besides it
/// (`Add`), every item (`All`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionGesture {
    Replace,
    Toggle,
    Extend,
    Add,
    All,
}

/// A click's gesture: Shift extends from the anchor, Ctrl/Cmd toggles (both add the range); a
/// plain click (or one from a key) selects the item alone.
pub fn click_gesture(event: &PointerDetails) -> SelectionGesture {
    let toggle = event.keys.ctrl || event.keys.meta;
    match (event.keys.shift, toggle) {
        (true, true) => SelectionGesture::Add,
        (true, false) => SelectionGesture::Extend,
        (false, true) => SelectionGesture::Toggle,
        (false, false) => SelectionGesture::Replace,
    }
}

/// The gesture of a key a multiselectable collection's item gets: Ctrl/Cmd+Space toggles it, Select
/// All takes every item, Shift with a moving key reaches the item focus moved to and extends to it.
pub fn key_gesture(key: &str) -> Option<SelectionGesture> {
    match key {
        "ModSpace" => Some(SelectionGesture::Toggle),
        "SelectAll" => Some(SelectionGesture::All),
        "ShiftArrowUp" | "ShiftArrowDown" | "ShiftHome" | "ShiftEnd" | "ShiftPageUp" | "ShiftPageDown" => Some(SelectionGesture::Extend),
        _ => None,
    }
}

/// The selection after `gesture` on `target`, and the anchor after it (TSX `nextSelection`).
/// The items that can be selected are `len` keys in the order shown: `key_at` gives one by its
/// place, `position` finds a key's (so a collection of many items finds one without a scan). Keys
/// come in that order, then the selected ones it does not show (filtered out), which only a toggle,
/// an added range or select all keeps. A range runs from `anchor` while the order shows it, else
/// from the first selected item shown, else from `target`. The anchor returned is the item of a
/// press or toggle, else the item a range runs from. Costs the selection and the range, not the
/// whole order (but for `All`).
pub fn next_selection<K: Clone + PartialEq>(
    len: usize,
    key_at: impl Fn(usize) -> K,
    position: impl Fn(&K) -> Option<usize>,
    selected: &[K],
    anchor: Option<&K>,
    target: &K,
    gesture: SelectionGesture,
) -> (Vec<K>, K) {
    use SelectionGesture::*;
    let keep = !matches!(gesture, Replace | Extend);
    let target_at = position(target);
    let selected_at: Vec<Option<usize>> = selected.iter().map(&position).collect();
    let anchor_at = anchor.and_then(&position);
    let (from, from_at) = match (anchor, anchor_at) {
        (Some(anchor), Some(at)) => (anchor.clone(), Some(at)),
        _ => match selected_at.iter().flatten().min() {
            Some(&first) => (key_at(first), Some(first)),
            None => (target.clone(), target_at),
        },
    };
    // The range from `from` to `target`: positions in `order`, or `target` alone.
    let range = || match (from_at, target_at) {
        (Some(start), Some(end)) => Ok(start.min(end)..start.max(end) + 1),
        _ => Err(()),
    };
    // What is chosen: positions shown, and whether `target` itself is chosen when not shown.
    let mut shown: Vec<usize> = if keep { selected_at.iter().flatten().copied().collect() } else { Vec::new() };
    let mut target_chosen = keep && selected.contains(target);
    match gesture {
        Replace => target_chosen = true,
        Toggle => {
            target_chosen = !target_chosen;
            if let Some(at) = target_at {
                match shown.iter().position(|&known| known == at) {
                    Some(found) => {
                        shown.swap_remove(found);
                    }
                    None => shown.push(at),
                }
            }
        }
        Extend | Add => match range() {
            Ok(range) => shown.extend(range),
            Err(()) => target_chosen = true,
        },
        All => {}
    }
    if gesture == Replace
        && let Some(at) = target_at
    {
        shown.push(at);
    }
    let mut keys: Vec<K> = if gesture == All {
        (0..len).map(&key_at).collect()
    } else {
        shown.sort_unstable();
        shown.dedup();
        shown.iter().map(|&at| key_at(at)).collect()
    };
    // The selected keys `order` does not show, in their order (unique, as the selection is).
    for (key, at) in selected.iter().zip(&selected_at) {
        let chosen = if key == target { target_chosen } else { keep };
        if at.is_none() && chosen {
            keys.push(key.clone());
        }
    }
    let anchor = if matches!(gesture, Replace | Toggle) { target.clone() } else { from };
    (keys, anchor)
}

/// What TreeView's and DataGrid's tests compare documents by.
#[cfg(test)]
pub(crate) mod testing {
    use crate::testing::Headless;
    use rustc_hash::FxHashMap;
    use serde_json::Value;

    /// The app's document with the ids the runtime makes named by where they first show, so two
    /// mounts of one view compare equal: arena ids (`12.3`) blanked, `use_id`'s (`tarve-4`) and those
    /// of parts named after one (`tarve-4-node-a`) numbered in order, one number per made id (a part
    /// not named after its own root's id still differs).
    pub(crate) fn shape(app: &mut Headless) -> Value {
        fn made(text: &str) -> Option<(&str, &str)> {
            let digits = text.strip_prefix("tarve-")?;
            let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
            let (made, rest) = text.split_at("tarve-".len() + end);
            (end > 0 && (rest.is_empty() || rest.starts_with('-'))).then_some((made, rest))
        }
        fn blank(value: &mut Value, numbers: &mut FxHashMap<String, usize>) {
            match value {
                Value::String(text) => {
                    let arena = text.split_once('.').is_some_and(|(index, generation)| {
                        !index.is_empty() && !generation.is_empty() && index.bytes().chain(generation.bytes()).all(|c| c.is_ascii_digit())
                    });
                    if arena {
                        *text = "#".into();
                    } else if let Some((id, rest)) = made(text) {
                        let count = numbers.len();
                        let number = *numbers.entry(id.to_string()).or_insert(count);
                        *text = format!("tarve-#{number}{rest}");
                    }
                }
                Value::Array(items) => items.iter_mut().for_each(|item| blank(item, numbers)),
                Value::Object(members) => members.values_mut().for_each(|member| blank(member, numbers)),
                _ => {}
            }
        }
        let mut document = app.document();
        blank(&mut document, &mut FxHashMap::default());
        document
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SelectionGesture::*;

    fn next(order: &[&str], selected: &[&str], anchor: Option<&str>, target: &str, gesture: SelectionGesture) -> (Vec<String>, String) {
        let order: Vec<String> = order.iter().map(|key| key.to_string()).collect();
        let selected: Vec<String> = selected.iter().map(|key| key.to_string()).collect();
        let anchor = anchor.map(str::to_string);
        next_selection(order.len(), |at| order[at].clone(), |key| order.iter().position(|known| known == key), &selected, anchor.as_ref(), &target.to_string(), gesture)
    }

    #[test]
    fn a_press_selects_alone_and_moves_the_anchor() {
        assert_eq!(next(&["a", "b", "c"], &["a", "b"], Some("a"), "c", Replace), (vec!["c".into()], "c".into()));
    }

    #[test]
    fn a_toggle_keeps_the_rest_in_order() {
        assert_eq!(next(&["a", "b", "c"], &["c"], None, "a", Toggle).0, ["a", "c"]);
        assert_eq!(next(&["a", "b", "c"], &["a", "c"], None, "a", Toggle).0, ["c"]);
    }

    #[test]
    fn a_range_runs_from_the_anchor_or_the_first_selected() {
        assert_eq!(next(&["a", "b", "c", "d"], &["b"], Some("b"), "d", Extend), (vec!["b".into(), "c".into(), "d".into()], "b".into()));
        assert_eq!(next(&["a", "b", "c", "d"], &["c"], Some("gone"), "a", Extend), (vec!["a".into(), "b".into(), "c".into()], "c".into()));
        assert_eq!(next(&["a", "b", "c", "d"], &["d"], Some("a"), "b", Add).0, ["a", "b", "d"]);
    }

    #[test]
    fn hidden_selected_items_stay_only_through_keeping_gestures() {
        assert_eq!(next(&["a", "b"], &["x", "a"], None, "b", All).0, ["a", "b", "x"]);
        assert_eq!(next(&["a", "b"], &["x"], None, "b", Replace).0, ["b"]);
        assert_eq!(next(&["a", "b"], &["x"], None, "a", Toggle).0, ["a", "x"]);
    }

    #[test]
    fn gestures_of_clicks_and_keys() {
        let mut click = crate::event::NO_POINTER;
        assert_eq!(click_gesture(&click), Replace);
        click.keys.ctrl = true;
        assert_eq!(click_gesture(&click), Toggle);
        click.keys.shift = true;
        assert_eq!(click_gesture(&click), Add);
        click.keys.ctrl = false;
        assert_eq!(click_gesture(&click), Extend);
        assert_eq!(key_gesture("ModSpace"), Some(Toggle));
        assert_eq!(key_gesture("SelectAll"), Some(All));
        assert_eq!(key_gesture("ShiftEnd"), Some(Extend));
        assert_eq!(key_gesture("ArrowDown"), None);
    }
}
