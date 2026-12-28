//! `<Overflow id items renderItem renderOverflow itemKey gap direction max>`
//! (packages/core/src/components/overflow.ts): a row (or column) showing the leading items that
//! fit and handing the rest to `renderOverflow(hidden)`, a toolbar's "more" menu. What fits is
//! decided from the sizes native reports (`onSize`): items keep their last size while hidden
//! (`display: none`), so they come back without a trial layout; one never measured is shown to
//! be measured. The box clips meanwhile. Give it a bounded main size, or `max` to let it grow with
//! its items up to a limit.
use super::layout::SidesOptions;
use super::virtual_list::{ItemRender, Kept, ListClone, ListEq, ListKey, RefFn};
use super::View;
use crate::dom::attr::AttrDef;
use super::collection_selection::{Collection, IntoCollection};
use crate::dom::kind::{Content, Kind};
use crate::dom::{D_STYLE, Dom, El, Node};
use crate::elements::{ElementProps, Tag};
use crate::event::{ON_SIZE, SizeEvent};
use crate::props::{IntoProp, Prop, create};
use crate::reactive::{Signal, computed, signal, untrack};
use crate::style::{Style, StyleKey, StyleValue};
use crate::surface::{TagInfo, props};
use rustc_hash::{FxHashMap, FxHashSet};
use std::marker::PhantomData;
use std::rc::Rc;

/// What an Overflow's builder holds beside its element.
pub struct OverflowState<T: 'static> {
    items: Option<Collection<T>>,
    render_item: Option<ItemRender<T>>,
    render_overflow: Option<Rc<dyn Fn(Vec<T>) -> Node>>,
    item_key: Option<RefFn<T, ListKey>>,
    gap: Option<Prop<f64>>,
    direction: Option<Prop<String>>,
    max: Option<Prop<f64>>,
}

impl<T> Default for OverflowState<T> {
    fn default() -> Self {
        Self { items: None, render_item: None, render_overflow: None, item_key: None, gap: None, direction: None, max: None }
    }
}

static DIRECTION: AttrDef = AttrDef { name: "direction", apply: |_, _| {} };
static MAX: AttrDef = AttrDef { name: "max", apply: |_, _| {} };

fn column(el: &El) -> bool {
    el.attr("direction").is_some_and(|direction| direction.as_text() == "column")
}

/// The box's look: laid out along `direction`, clipping, shrinking, up to `max`.
fn look(el: &El) -> Style {
    let column = column(el);
    let style = Style::new()
        .with(StyleKey::Direction, if column { "column" } else { "row" })
        .with(StyleKey::Align, if column { "stretch" } else { "center" })
        .with(StyleKey::Overflow, "hidden")
        .with(StyleKey::MinWidth, 0)
        .with(StyleKey::MinHeight, 0)
        .with(StyleKey::Shrink, 1);
    match el.attr("max").and_then(|max| max.as_number()) {
        Some(max) => style.with(if column { StyleKey::MaxHeight } else { StyleKey::MaxWidth }, max),
        None => style,
    }
}

fn resolve(_: &Dom, el: &El) -> (&'static str, Content) {
    (if column(el) { "column" } else { "row" }, Content::Block)
}

static KIND: Kind = Kind { defaults: Some(look), resolve: Some(resolve), ..Kind::block("Overflow", "row") };

/// The tag of an Overflow of `T`s.
#[doc(hidden)]
pub struct OverflowTag<T>(PhantomData<fn() -> T>);

impl<T: 'static> Tag for OverflowTag<T> {
    type State = OverflowState<T>;

    fn kind() -> &'static Kind {
        &KIND
    }

    const INFO: &'static TagInfo = &TagInfo {
        name: "Overflow",
        props: &[ElementProps::<Self>::COMMON, ElementProps::<Self>::BASE, ElementProps::<Self>::ARIA, ElementProps::<Self>::OWN],
    };
}

pub type OverflowProps<T> = ElementProps<OverflowTag<T>>;

props! {
    impl ElementProps<OverflowTag<T>> where [T: ::core::any::Any] => OWN {
        /// The items, of a type that derives `Clone` and `PartialEq` (as a List's): a list, a signal
        /// or computed holding one (read in place), or a closure giving one. As `items` changes, a
        /// kept item renders again only when it changed, or its index for a render that reads it.
        pub fn items<M>(mut self, items: impl IntoCollection<T, M>) -> Self {
            self.state.items = Some(items.into_collection());
            self
        }

        /// An item, of it and its index; `renderItem={|item| …}`, of the item alone, is not
        /// rendered again when the item only moves.
        pub fn renderItem<V: crate::view::View>(mut self, render: impl Fn(T, usize) -> V + 'static) -> Self {
            self.state.render_item = Some(ItemRender::of_index(render));
            self
        }

        /// The control for the items that do not fit (a "more" button); not shown while all fit.
        pub fn renderOverflow<V: crate::view::View>(mut self, render: impl Fn(Vec<T>) -> V + 'static) -> Self {
            self.state.render_overflow = Some(Rc::new(move |hidden| render(hidden).into_node()));
            self
        }

        /// An item's stable key (its index by default).
        pub fn itemKey<K: Into<ListKey>>(mut self, key: impl Fn(&T, usize) -> K + 'static) -> Self {
            self.state.item_key = Some(Rc::new(move |item: &T, index| key(item, index).into()));
            self
        }

        /// The space between items (0).
        pub fn gap(mut self, gap: impl IntoProp<Prop<f64>>) -> Self {
            self.state.gap = Some(gap.into_prop());
            self
        }

        /// The main axis (`row`).
        ["column", "row"]
        pub fn direction(mut self, direction: impl IntoProp<Prop<String>>) -> Self {
            let direction = direction.into_prop();
            self.element().attr_marking(&DIRECTION, direction.clone(), D_STYLE);
            self.state.direction = Some(direction);
            self
        }

        /// The space on the main axis (border box): the box sizes to its items up to it and decides
        /// what fits against it, in a container that grows with its content.
        pub fn max(mut self, max: impl IntoProp<Prop<f64>>) -> Self {
            let max = max.into_prop();
            self.element().attr_marking(&MAX, max.clone(), D_STYLE);
            self.state.max = Some(max);
            self
        }

        /// A length, or `{ top, right, bottom, left }` sides.
        {object: SidesOptions}
        pub fn padding(self, padding: impl IntoProp<Prop<StyleValue>>) -> Self {
            self.style_key(StyleKey::Padding, padding.into_prop())
        }

        pub fn flex(self, flex: impl IntoProp<Prop<StyleValue>>) -> Self {
            self.style_key(StyleKey::Flex, flex.into_prop())
        }

        /// Taken and left to the box's own alignment (`center` in a row, `stretch` in a column) or
        /// its `style`, as in TSX.
        ["start", "center", "end", "stretch", "baseline", "flex-start", "flex-end"]
        pub fn align(self, _align: impl IntoProp<Prop<String>>) -> Self {
            self
        }

        ["start", "center", "end", "between", "around", "evenly", "stretch", "flex-start", "flex-end"]
        pub fn justify(self, justify: impl IntoProp<Prop<String>>) -> Self {
            self.style_key(StyleKey::Justify, justify.into_prop())
        }
    }
}

#[allow(non_snake_case)]
impl<T: 'static> ElementProps<OverflowTag<T>> {
    /// `renderItem` of the item alone, what `view!` calls for `renderItem={|item| …}`: an item
    /// that only moves is not rendered again.
    pub fn renderItemAlone<V: crate::view::View>(mut self, render: impl Fn(T) -> V + 'static) -> Self {
        self.state.render_item = Some(ItemRender::of_item(render));
        self
    }

    /// `renderItem={|item, _| …}`, what `view!` calls for a closure whose index is `_`: unread,
    /// so an item of itself alone (`renderItemAlone`).
    pub fn renderItemUnread<V: crate::view::View>(self, render: impl Fn(T, usize) -> V + 'static) -> Self {
        self.renderItemAlone(move |item| render(item, 0))
    }
}

/// How many leading items fit in `available`, `gap` apart, keeping `more` for the overflow
/// control when some do not (overflow.ts `overflowVisibleCount`). Unknown sizes count as fitting:
/// they show, so the next layout measures them.
fn visible_count(sizes: impl Iterator<Item = Option<f64>> + Clone, available: Option<f64>, gap: f64, more: f64) -> usize {
    let Some(available) = available else {
        return sizes.count();
    };
    let (count, total) = sizes.clone().enumerate().fold((0, 0.0), |(_, total), (index, size)| {
        (index + 1, total + size.unwrap_or(0.0) + if index > 0 { gap } else { 0.0 })
    });
    if total <= available + 0.5 {
        return count;
    }
    let mut used = more;
    sizes
        .take_while(|size| {
            used += size.unwrap_or(0.0) + gap;
            used <= available + 0.5
        })
        .count()
}

/// How many leading items of `sizes` (main-axis sizes, `None` while unmeasured) fit in `available`,
/// `gap` apart, keeping `more` for the overflow control when some do not (overflow.ts
/// `overflowVisibleCount`). All of them without an `available` size.
pub fn overflow_visible_count(sizes: &[Option<f64>], available: Option<f64>, gap: f64, more: Option<f64>) -> usize {
    visible_count(sizes.iter().copied(), available, gap, more.unwrap_or(0.0))
}

/// What an item is known by: its key's identity.
fn identity(key: &ListKey) -> String {
    format!("{key:?}")
}

/// `keys` told apart, as TSX tells children of one key apart by their order: the first of a key
/// keeps it, a later one gets `#` and which copy it is.
fn told_apart(keys: Vec<String>) -> Vec<String> {
    let unique = {
        let mut seen: FxHashSet<&str> = FxHashSet::default();
        keys.iter().all(|key| seen.insert(key))
    };
    if unique {
        return keys;
    }
    let mut copies: FxHashMap<String, usize> = FxHashMap::default();
    keys.into_iter()
        .map(|key| {
            let copy = copies.entry(key.clone()).or_default();
            *copy += 1;
            if *copy == 1 { key } else { format!("{key}#{}", *copy - 1) }
        })
        .collect()
}

/// A size along the main axis: of the content box, or of the border box.
fn main_size(column: bool, size: &SizeEvent, border: bool) -> f64 {
    match (column, border) {
        (false, false) => size.width,
        (false, true) => size.border_width,
        (true, false) => size.height,
        (true, true) => size.border_height,
    }
}

#[allow(non_snake_case)]
pub fn Overflow<T: ListClone + ListEq + 'static>(props: OverflowProps<T>) -> Node {
    props.render(|root, state| {
        let OverflowState { items, render_item, render_overflow, item_key, gap, direction, max } = state;
        if let Some(direction) = direction.as_ref().and_then(|direction| untrack(|| direction.present())).filter(|direction| direction != "row" && direction != "column") {
            panic!("Unsupported Overflow direction: {direction}");
        }
        if let Some(max) = max.as_ref().and_then(|max| untrack(|| max.present())).filter(|max| max.is_nan() || *max < 0.0) {
            panic!("Overflow max must be a non-negative number: {max}");
        }
        let column: Rc<dyn Fn() -> bool> = Rc::new(move || direction.as_ref().is_some_and(|direction| direction.present().is_some_and(|direction| direction == "column")));
        let gap = gap.map_or(Prop::Static(0.0), |gap| gap.with_default(0.0));
        root.style_key(StyleKey::Gap, gap.clone());
        let render_item = render_item.unwrap_or_else(|| panic!("tarve: Overflow needs renderItem"));
        let items = items.unwrap_or_default();
        let keys = {
            let items = items.clone();
            computed(move || items.with(|items| told_apart(items.iter().enumerate().map(|(index, item)| identity(&key_of(&item_key, item, index))).collect())))
        };
        let container: Signal<Option<f64>> = signal(None);
        let inset: Signal<Option<f64>> = signal(None);
        let more: Signal<Option<f64>> = signal(None);
        let sizes: Signal<FxHashMap<String, f64>> = signal(FxHashMap::default());
        let has_overflow = render_overflow.is_some();
        let visible = computed(move || {
            let available = match max.as_ref().and_then(Prop::present) {
                Some(max) => Some((max - inset.get().unwrap_or(0.0)).max(0.0)),
                None => container.get(),
            };
            let more = if has_overflow { more.get().unwrap_or(0.0) } else { 0.0 };
            let gap = gap.get();
            keys.with(|keys| sizes.with(|sizes| visible_count(keys.iter().map(|key| sizes.get(key).copied()), available, gap, more)))
        });
        let shown = computed(move || {
            let count = visible.get();
            keys.with(|keys| keys.iter().take(count).cloned().collect::<FxHashSet<_>>())
        });
        {
            let column = column.clone();
            root.on_also(ON_SIZE, move |size: SizeEvent| {
                let column = column();
                let content = main_size(column, &size, false);
                container.set(Some(content));
                inset.set(Some(main_size(column, &size, true) - content));
            });
        }
        // Reactive items: a kept item shows what its key holds now, rendered again only when that
        // changed (TSX renders every item anew, an unchanged one rendering the same).
        let kept: Option<Kept<String, T>> = items.is_dynamic().then(Kept::default);
        let rows = {
            let items = items.clone();
            let column = column.clone();
            move || {
                let items = items.get();
                let keys = keys.get();
                let render_item = render_item.clone();
                let column = column.clone();
                let kept = kept.clone();
                untrack(move || {
                    if sizes.with_untracked(|sizes| sizes.len() > keys.len()) {
                        let live: FxHashSet<&String> = keys.iter().collect();
                        sizes.update(|sizes| sizes.retain(|key, _| live.contains(key)));
                    }
                    items
                        .into_iter()
                        .zip(keys)
                        .enumerate()
                        .map(|(index, (item, mine))| {
                            let column = column.clone();
                            let measured = mine.clone();
                            let styled = mine.clone();
                            let content: Box<dyn FnOnce() -> Node> = match &kept {
                                None => {
                                    let render = render_item.render.clone();
                                    Box::new(move || render(item, index))
                                }
                                Some(kept) => {
                                    kept.moved(&mine, &item, index, render_item.by_index);
                                    Box::new(kept.content(mine.clone(), item, index, render_item.render.clone()))
                                }
                            };
                            // Kept whole by its key while the items change: its content shows the
                            // item now at its key (`Kept::moved`), rendered again only when that changed.
                            crate::keyed::component(crate::keyed::hash(&mine), move || create(View, move |p| {
                                p.key(mine)
                                    .onSize(move |size| {
                                        if !shown.with_untracked(|shown| shown.contains(&measured)) {
                                            return;
                                        }
                                        let size = main_size(column(), &size, true);
                                        if sizes.with_untracked(|sizes| sizes.get(&measured) != Some(&size)) {
                                            sizes.update(|sizes| {
                                                sizes.insert(measured.clone(), size);
                                            });
                                        }
                                    })
                                    .style(move || {
                                        let style = Style::new().with(StyleKey::Shrink, 0);
                                        if shown.with(|shown| shown.contains(&styled)) { style } else { style.with(StyleKey::Display, "none") }
                                    })
                                    .children(content)
                            }))
                        })
                        .collect::<Vec<_>>()
                })
            }
        };
        let control = move || {
            let render_overflow = render_overflow.clone()?;
            let count = visible.get();
            let hidden = items.with(|items| (count < items.len()).then(|| items[count..].to_vec()))?;
            let column = column.clone();
            Some(untrack(move || {
                create(View, move |p| {
                    p.onSize(move |size| more.set(Some(main_size(column(), &size, true))))
                        .style(Style::new().with(StyleKey::Shrink, 0))
                        .children(move || render_overflow(hidden))
                })
            }))
        };
        root.children((rows, control));
        root.into_node()
    })
}

fn key_of<T>(item_key: &Option<RefFn<T, ListKey>>, item: &T, index: usize) -> ListKey {
    match item_key {
        Some(key) => key(item, index),
        None => ListKey::from(index),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::visible_count;
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::{Value, json};

    fn sized(width: f64) -> Vec<Value> {
        vec![json!({ "width": width, "height": 20, "borderBox": { "width": width, "height": 20 } })]
    }

    fn tools() -> Headless {
        Headless::new(
            || {
                view! {
                    <Overflow id="tools" items={["a", "b", "c"]} gap={4} renderItem={move |item, _| <Text>{item}</Text>}
                        renderOverflow={move |hidden| <Text>{hidden.join(",")}</Text>} itemKey={move |item, _| *item} />
                }
            },
            None,
        )
    }

    fn shown(app: &mut Headless) -> Vec<bool> {
        let root = app.document()["root"]["children"][0].clone();
        root["children"].as_array().unwrap().iter().take(3).map(|item| item["style"]["display"] != json!("none")).collect()
    }

    #[test]
    fn the_count_keeps_room_for_the_control() {
        let sizes = [Some(50.0), Some(50.0), Some(50.0)];
        assert_eq!(visible_count(sizes.into_iter(), None, 4.0, 30.0), 3, "nothing measured: all show");
        assert_eq!(visible_count(sizes.into_iter(), Some(158.0), 4.0, 30.0), 3, "all fit");
        assert_eq!(visible_count(sizes.into_iter(), Some(120.0), 4.0, 30.0), 1, "one and the control");
        assert_eq!(visible_count([None, Some(500.0)].into_iter(), Some(100.0), 0.0, 0.0), 1, "an unknown size fits");
    }

    #[test]
    fn items_that_do_not_fit_go_to_the_control_and_come_back() {
        let mut app = tools();
        let root = app.document()["root"]["children"][0].clone();
        assert_eq!(root["kind"], json!("row"), "{root}");
        assert_eq!(root["style"]["overflow"], json!("hidden"), "{root}");
        assert_eq!(root["children"].as_array().map(Vec::len), Some(3), "all show until measured: {root}");
        for index in 0..3 {
            app.fire(&[0, index], "onSize", &sized(50.0)).unwrap();
        }
        app.fire(&[0], "onSize", &sized(120.0)).unwrap();
        assert_eq!(shown(&mut app), [true, true, false]);
        let control = app.document()["root"]["children"][0]["children"][3].clone();
        assert_eq!(control["children"][0]["text"], json!("c"), "{control}");
        app.fire(&[0, 3], "onSize", &sized(30.0)).unwrap();
        assert_eq!(shown(&mut app), [true, false, false], "room kept for the control");
        assert_eq!(app.document()["root"]["children"][0]["children"][3]["children"][0]["text"], json!("b,c"));
        app.fire(&[0], "onSize", &sized(400.0)).unwrap();
        assert_eq!(shown(&mut app), [true, true, true], "hidden items keep their size and come back");
        assert!(app.document()["root"]["children"][0]["children"][3].is_null(), "no control while all fit");
    }

    #[test]
    fn a_column_with_max_decides_against_max() {
        let mut app = Headless::new(
            || view! { <Overflow id="c" direction="column" max={60} items={vec![1, 2, 3]} renderItem={move |item: i32, _| <Text>{item}</Text>} /> },
            None,
        );
        let root = app.document()["root"]["children"][0].clone();
        assert_eq!(root["kind"], json!("column"), "{root}");
        assert_eq!(root["style"]["maxHeight"], json!(60), "{root}");
        assert_eq!(root["style"]["align"], json!("stretch"), "{root}");
        let tall = vec![json!({ "width": 10, "height": 25, "borderBox": { "width": 10, "height": 25 } })];
        for index in 0..3 {
            app.fire(&[0, index], "onSize", &tall).unwrap();
        }
        let root = app.document()["root"]["children"][0].clone();
        let hidden: Vec<bool> = root["children"].as_array().unwrap().iter().map(|item| item["style"]["display"] == json!("none")).collect();
        assert_eq!(hidden, [false, false, true]);
    }

    /// A column of three 25 px items under `max`, measured.
    fn measured_column(max: impl FnOnce() -> Prop<f64> + 'static) -> Headless {
        let mut app = Headless::new(
            move || {
                let max = max();
                view! { <Overflow id="c" direction="column" max={max} items={vec![1, 2, 3]} renderItem={move |item: i32, _| <Text>{item}</Text>} /> }
            },
            None,
        );
        let tall = vec![json!({ "width": 10, "height": 25, "borderBox": { "width": 10, "height": 25 } })];
        for index in 0..3 {
            app.fire(&[0, index], "onSize", &tall).unwrap();
        }
        app
    }

    #[test]
    fn max_follows_a_signal() {
        let slot = std::rc::Rc::new(std::cell::Cell::new(None));
        let handle = slot.clone();
        let mut moved = measured_column(move || {
            let max = signal(200.0);
            handle.set(Some(max));
            crate::IntoProp::<Prop<f64>>::into_prop(max)
        });
        slot.get().unwrap().set(60.0);
        moved.advance(std::time::Duration::ZERO);
        let reactive = without_ids(moved.document()["root"].clone());
        drop(moved);
        let fresh = without_ids(measured_column(|| Prop::Static(60.0)).document()["root"].clone());
        assert_eq!(reactive, fresh);
    }

    #[test]
    fn items_follow_a_signal() {
        let slot = std::rc::Rc::new(std::cell::Cell::new(None));
        let handle = slot.clone();
        let mut moved = Headless::new(
            move || {
                let items = signal(vec!["a".to_string()]);
                handle.set(Some(items));
                view! { <Overflow items={items} renderItem={move |item: String, _| <Text>{item}</Text>} /> }
            },
            None,
        );
        slot.get().unwrap().set(vec!["a-b".to_string()]);
        moved.advance(std::time::Duration::ZERO);
        let reactive = without_ids(moved.document()["root"].clone());
        drop(moved);
        let mut fresh = Headless::new(|| view! { <Overflow items={vec!["a-b".to_string()]} renderItem={move |item: String, _| <Text>{item}</Text>} /> }, None);
        assert_eq!(reactive, without_ids(fresh.document()["root"].clone()));
    }

    /// A change of `items` renders a kept item again only when it changed, or its index for a
    /// render that reads it (`renderItem={|item, index| …}`, not `renderItem={|item| …}`); every
    /// kept key keeps its box, and the items show what a fresh mount shows.
    #[test]
    fn a_change_renders_only_the_items_it_changes() {
        use std::cell::Cell;
        use std::collections::HashSet;
        use std::rc::Rc;
        type Item = (u32, String);
        const N: u32 = 10;
        let overflow = |items: Signal<Vec<Item>>, rendered: Rc<Cell<usize>>, by_index: bool| {
            move || {
                let key = |item: &Item, _| f64::from(item.0);
                if by_index {
                    let render = move |item: Item, _: usize| {
                        rendered.set(rendered.get() + 1);
                        view! { <Text>{item.1}</Text> }
                    };
                    view! { <Overflow<Item> items={items} itemKey={key} renderItem={render} /> }.into_node()
                } else {
                    view! {
                        <Overflow<Item> items={items} itemKey={key} renderItem={move |item: Item| {
                            rendered.set(rendered.get() + 1);
                            view! { <Text>{item.1}</Text> }
                        }} />
                    }
                    .into_node()
                }
            }
        };
        // Each item's box id and text.
        let boxes = |app: &mut Headless| {
            let document = app.document();
            let boxes = document["root"]["children"][0]["children"].as_array().cloned().unwrap_or_default();
            boxes.iter().map(|item| (item["id"].as_str().unwrap_or_default().to_string(), item["children"][0]["text"].as_str().unwrap_or_default().to_string())).collect::<Vec<_>>()
        };
        let half = N as usize / 2;
        type Step = (&'static str, fn(&mut Vec<Item>), usize, usize);
        // A change, and the items it renders with and without the index.
        let steps: [Step; 5] = [
            ("one item changed", |items| items[N as usize / 2].1.push('!'), 1, 1),
            ("one appended", |items| items.push((N, "new".into())), 1, 1),
            ("one removed from the middle (the items after it move up)", |items| {
                items.remove(N as usize / 2);
            }, half, 0),
            ("reversed", |items| items.reverse(), N as usize, 0),
            ("cleared", |items| items.clear(), 0, 0),
        ];
        let keys = |items: &Vec<Item>| items.iter().map(|item| item.0).collect::<HashSet<u32>>();
        let ids = |boxes: &[(String, String)]| boxes.iter().map(|(id, _)| id.clone()).collect::<HashSet<String>>();
        let texts = |boxes: &[(String, String)]| boxes.iter().map(|(_, text)| text.clone()).collect::<Vec<_>>();
        for by_index in [true, false] {
            let rendered = Rc::new(Cell::new(0));
            let items = signal((0..N).map(|id| (id, format!("item {id}"))).collect::<Vec<Item>>());
            let mut app = Headless::new(overflow(items, rendered.clone(), by_index), None);
            assert_eq!(rendered.replace(0), N as usize);
            let mut before = boxes(&mut app);
            for (step, change, with_index, alone) in steps {
                let keys_before = items.with(keys);
                items.update(change);
                app.advance(std::time::Duration::ZERO);
                let renders = if by_index { with_index } else { alone };
                assert_eq!(rendered.replace(0), renders, "{step} (index read: {by_index}): items rendered");
                let after = boxes(&mut app);
                let mut fresh = Headless::new(overflow(signal(items.get()), Rc::default(), by_index), None);
                assert_eq!(texts(&after), texts(&boxes(&mut fresh)), "{step} (index read: {by_index}): as a fresh mount shows");
                let kept = items.with(keys).intersection(&keys_before).count();
                assert_eq!(ids(&before).intersection(&ids(&after)).count(), kept, "{step} (index read: {by_index}): every kept key keeps its box, and only those");
                before = after;
            }
        }
    }

    /// A node tree without its native ids, which rebuilt nodes take anew.
    pub(crate) fn without_ids(mut node: Value) -> Value {
        if let Some(fields) = node.as_object_mut() {
            fields.remove("id");
            if let Some(Value::Array(children)) = fields.get_mut("children") {
                for child in children.iter_mut() {
                    *child = without_ids(child.take());
                }
            }
        }
        node
    }
}
