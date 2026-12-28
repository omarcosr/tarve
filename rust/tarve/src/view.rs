//! `View`: anything markup may place. Building one creates its elements at once and returns
//! their `Node`; a closure is a dynamic region, built again when what it read changes (a
//! closure giving text only sets that text).
use crate::dom::{self, Element, Key, Node};
use crate::keyed;
use crate::reactive::{Computed, Owner, Signal, region_effect, untrack};
use crate::rerun;
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub trait View {
    /// Builds the view's elements.
    fn into_node(self) -> Node;

    /// Builds the view in place of `previous` (what the last run of the same region built),
    /// reusing what it can: text over text sets the text and takes `previous` (leaving it empty).
    /// Else `previous` stays for the region, whose new elements take its native nodes over.
    #[doc(hidden)]
    fn rebuild_in(self, previous: &mut Node) -> Node
    where
        Self: Sized,
    {
        let _ = previous;
        self.into_node()
    }
}

impl View for Node {
    fn into_node(self) -> Node {
        self
    }
}

/// Markup written as a prop's value (`separator={<Icon name="x" />}`), as `view!` passes it: what
/// builds it. A prop that places it once builds it there; a prop whose type asks for a builder
/// (`Fn() -> Node`, as Breadcrumb's `separator`, shown in every gap) builds it again for each
/// place, as TSX places the same element in each. Markup that moves a captured value out of its
/// closure builds once only: such a prop is a compile error saying which value it moves.
#[doc(hidden)]
pub struct Markup<F>(pub F);

impl<F: FnOnce() -> Node> View for Markup<F> {
    fn into_node(self) -> Node {
        (self.0)()
    }
}

impl View for () {
    fn into_node(self) -> Node {
        Node::empty()
    }
}

/// The arms of a child `c ? a : b` that may differ in type (`{ok ? "yes" : count}`), as `view!`
/// writes them: TSX takes either, so the arm taken is built, or built in place of the last one, as
/// itself (text over text only sets the text).
#[doc(hidden)]
pub enum Either<A, B> {
    A(A),
    B(B),
}

impl<A: View, B: View> View for Either<A, B> {
    fn into_node(self) -> Node {
        match self {
            Either::A(a) => a.into_node(),
            Either::B(b) => b.into_node(),
        }
    }

    fn rebuild_in(self, previous: &mut Node) -> Node {
        match self {
            Either::A(a) => a.rebuild_in(previous),
            Either::B(b) => b.rebuild_in(previous),
        }
    }
}

/// As in JSX, `true` and `false` render nothing (`{cond && <X/>}` is `cond.then(|| …)`).
impl View for bool {
    fn into_node(self) -> Node {
        Node::empty()
    }
}

/// Text over the text `previous` holds: the same piece, its text set.
fn rebuild_text(text: Cow<'static, str>, previous: &mut Node) -> Node {
    if let [key] = previous.keys() {
        let key = *key;
        let reused = dom::with(|dom| {
            if dom.get(key).is_some_and(|el| el.is_text()) {
                dom.set_text(key, text.clone());
                true
            } else {
                false
            }
        });
        if reused {
            return std::mem::take(previous);
        }
    }
    dom::text_node(text)
}

macro_rules! text_view {
    ($($type:ty => |$value:ident| $text:expr;)*) => {$(
        impl View for $type {
            fn into_node(self) -> Node {
                let $value = self;
                dom::text_node($text)
            }

            fn rebuild_in(self, previous: &mut Node) -> Node {
                let $value = self;
                rebuild_text($text, previous)
            }
        }
    )*};
}

/// Numbers and characters as text, owned or borrowed (`{i}` over `iter()`).
macro_rules! display_view {
    ($($type:ty)*) => {
        text_view! { $($type => |n| Cow::Owned(n.to_string());)* }
        $(impl View for &$type {
            fn into_node(self) -> Node {
                dom::text_node(Cow::Owned(self.to_string()))
            }

            fn rebuild_in(self, previous: &mut Node) -> Node {
                rebuild_text(Cow::Owned(self.to_string()), previous)
            }
        })*
    };
}

text_view! {
    &'static str => |text| Cow::Borrowed(text);
    &&'static str => |text| Cow::Borrowed(*text);
    String => |text| Cow::Owned(text);
    &String => |text| Cow::Owned(text.clone());
    Cow<'static, str> => |text| text;
    Rc<str> => |text| Cow::Owned(text.to_string());
}

display_view!(char i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize f32 f64);

/// A signal as a child: its value, updated in place when it changes (text sets only the text).
impl<T: View + Clone + 'static> View for Signal<T> {
    fn into_node(self) -> Node {
        dynamic(move || self.get())
    }
}

impl<T: View + Clone + 'static> View for Computed<T> {
    fn into_node(self) -> Node {
        dynamic(move || self.get())
    }
}

impl<V: View> View for Option<V> {
    fn into_node(self) -> Node {
        match self {
            Some(view) => view.into_node(),
            None => Node::empty(),
        }
    }

    fn rebuild_in(self, previous: &mut Node) -> Node {
        match self {
            Some(view) => view.rebuild_in(previous),
            None => Node::empty(),
        }
    }
}

impl<V: View> View for Vec<V> {
    fn into_node(self) -> Node {
        let mut node = Node::empty();
        for view in self {
            node.append(view.into_node());
        }
        node
    }
}

impl<V: View, const N: usize> View for [V; N] {
    fn into_node(self) -> Node {
        let mut node = Node::empty();
        for view in self {
            node.append(view.into_node());
        }
        node
    }
}

macro_rules! tuple_view {
    ($($name:ident)+) => {
        impl<$($name: View),+> View for ($($name,)+) {
            #[allow(non_snake_case)]
            fn into_node(self) -> Node {
                let ($($name,)+) = self;
                let mut node = Node::empty();
                $(node.append($name.into_node());)+
                node
            }
        }
    };
}

tuple_view!(A);
tuple_view!(A B);
tuple_view!(A B C);
tuple_view!(A B C D);
tuple_view!(A B C D E);
tuple_view!(A B C D E F);
tuple_view!(A B C D E F G);
tuple_view!(A B C D E F G H);
tuple_view!(A B C D E F G H I);
tuple_view!(A B C D E F G H I J);
tuple_view!(A B C D E F G H I J K);
tuple_view!(A B C D E F G H I J K L);
tuple_view!(A B C D E F G H I J K L M);
tuple_view!(A B C D E F G H I J K L M N);
tuple_view!(A B C D E F G H I J K L M N O);
tuple_view!(A B C D E F G H I J K L M N O P);
tuple_view!(A B C D E F G H I J K L M N O P Q);
tuple_view!(A B C D E F G H I J K L M N O P Q R);
tuple_view!(A B C D E F G H I J K L M N O P Q R S);
tuple_view!(A B C D E F G H I J K L M N O P Q R S T);
tuple_view!(A B C D E F G H I J K L M N O P Q R S T U);
tuple_view!(A B C D E F G H I J K L M N O P Q R S T U V);
tuple_view!(A B C D E F G H I J K L M N O P Q R S T U V W);
tuple_view!(A B C D E F G H I J K L M N O P Q R S T U V W X);

/// Iterators of views: each item's nodes in order. (A blanket impl over every iterator would
/// overlap the closure one, so the common adapters are listed.)
macro_rules! iterator_view {
    ($($type:ty where [$($bounds:tt)*];)*) => {$(
        impl<$($bounds)*> View for $type
        where
            $type: Iterator,
            <$type as Iterator>::Item: View,
        {
            fn into_node(self) -> Node {
                let mut node = Node::empty();
                for view in self {
                    node.append(view.into_node());
                }
                node
            }
        }
    )*};
}

iterator_view! {
    std::iter::Map<I, F> where [I, F];
    std::iter::FilterMap<I, F> where [I, F];
    std::iter::Filter<I, P> where [I, P];
    std::iter::FlatMap<I, U, F> where [I, U: IntoIterator, F];
    std::iter::Flatten<I> where [I: Iterator<Item: IntoIterator>];
    std::iter::Chain<A, B> where [A, B];
    std::iter::Rev<I> where [I];
    std::iter::Take<I> where [I];
    std::iter::Skip<I> where [I];
    std::iter::Once<T> where [T];
    std::vec::IntoIter<T> where [T];
}

/// A closure child: a dynamic region. It runs now and again each time what it read changes;
/// what it returns is built in place of the last value (text only updates the text).
impl<F, V> View for F
where
    F: Fn() -> V + 'static,
    V: View + 'static,
{
    fn into_node(self) -> Node {
        dynamic(self)
    }
}

/// What `f` builds from `prop`: built once for a fixed value, a region rebuilt as a reactive one
/// changes.
pub(crate) fn follow<T: Clone + 'static, V: View + 'static>(
    prop: crate::props::Prop<T>,
    f: impl Fn(T) -> V + 'static,
) -> Node {
    match prop {
        crate::props::Prop::Static(value) => f(value).into_node(),
        crate::props::Prop::Dynamic(read) => dynamic(move || f(read())),
    }
}

/// A region showing what `f` returns, rebuilt when what it read changes. Each run's owner holds
/// the run's signals and effects; the region goes with its anchor.
pub(crate) fn dynamic<V: View + 'static>(f: impl Fn() -> V + 'static) -> Node {
    dynamic_region(f).0
}

/// What a region keeps between its runs, and hands to the region that takes it over when the
/// content around it runs again (`rerun::nested`): its effect, which owns its last run, and that
/// run's record.
#[derive(Default)]
pub(crate) struct Kept {
    run: Cell<Option<crate::reactive::Id>>,
    record: RefCell<rerun::Record>,
}

/// `dynamic`, with the effect running the region (the owner of what each run builds). A run
/// builds its content again: its elements take over the native nodes of the last run's written at
/// the same place, its components keep their signals (`rerun`); the last run's effects end and
/// its cleanups run before it builds, what it made that the run did not take goes once it is
/// placed.
pub(crate) fn dynamic_region<V: View + 'static>(
    f: impl Fn() -> V + 'static,
) -> (Node, crate::reactive::Effect) {
    let anchor = Element::fragment(None);
    let key = anchor.key();
    let place = rerun::nested::<Kept>(rerun::REGION);
    let (ident, mut adopted) = (place.ident, place.old);
    // Only inside a run is there a later run to hand it to.
    let shared = place.in_run.then(|| {
        let kept = Rc::new(Kept::default());
        rerun::keep_nested(ident, kept.clone());
        kept
    });
    let own = Kept::default();
    let mut current: Option<Node> = None;
    let mut keys = keyed::Keys::default();
    let around = Owner::current();
    // Written inside a Field, what each run builds is still written there.
    let form = crate::elements::attrs::form_disabled();
    let region = region_effect(move || {
        let Some(me) = Owner::current() else {
            return;
        };
        let kept = shared.as_deref().unwrap_or(&own);
        let (from, record) = match adopted.take() {
            // The region this one takes over ended with the run around it.
            Some(old) => (old.run.get(), old.record.take()),
            None => (current.is_some().then_some(me.id), kept.record.take()),
        };
        let node = rerun::replacing(|| {
            let last = me.take_owned();
            // A run that panics ends the last one all the same: what it kept goes.
            let placed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                me.retire_taken(&last);
                let mut previous = current.take().unwrap_or_default();
                let named = if previous.keys().is_empty() {
                    dom::Named::default()
                } else {
                    dom::with(|dom| dom.named_under(previous.keys()))
                };
                let (node, record, named) = rerun::run(ident, record, from, me.id, named, || {
                    keyed::region(&mut keys, around, || {
                        let view = match &form {
                            None => f(),
                            Some(scope) => crate::elements::attrs::within(Some(scope.clone()), &f),
                        };
                        untrack(|| view.rebuild_in(&mut previous))
                    })
                });
                kept.record.replace(record);
                kept.run.set(Some(me.id));
                place_region(key, &node, previous.into_keys(), &named);
                node
            }));
            me.dispose_taken(last);
            placed.unwrap_or_else(|error| std::panic::resume_unwind(error))
        });
        current = Some(node);
    });
    own_region(key, region);
    (anchor.into_node(), region)
}

// `dynamic_region`'s parts that do not depend on the view: one copy for every region.
#[inline(never)]
fn place_region(key: Key, node: &Node, previous: Vec<Key>, named: &dom::Named) {
    let removed = dom::with(|dom| {
        let removed = dom.replace_children(key, node.keys().to_vec());
        dom.take_over(&previous, node.keys(), named);
        dom.settle_inherited();
        removed
    });
    dom::dispose(&removed);
}

#[inline(never)]
fn own_region(key: Key, region: crate::reactive::Effect) {
    dom::with(|dom| {
        if let Some(el) = dom.get_mut(key) {
            el.set_owner(Some(region.id()));
        }
    });
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    /// The app's document without its nodes' ids (another app numbers them otherwise).
    fn document<V: View + 'static>(view: impl FnOnce() -> V + 'static) -> serde_json::Value {
        let mut document = Headless::new(view, None).document();
        strip_ids(&mut document);
        document
    }

    fn strip_ids(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(map) => {
                map.remove("id");
                map.values_mut().for_each(strip_ids);
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(strip_ids),
            _ => {}
        }
    }

    /// Where `a` and `b` first differ: the path and both values.
    fn difference(a: &serde_json::Value, b: &serde_json::Value, path: String) -> Option<String> {
        use serde_json::Value;
        match (a, b) {
            (Value::Object(x), Value::Object(y)) => x.keys().chain(y.keys()).find_map(|k| {
                difference(
                    x.get(k).unwrap_or(&Value::Null),
                    y.get(k).unwrap_or(&Value::Null),
                    format!("{path}.{k}"),
                )
            }),
            (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x
                .iter()
                .zip(y)
                .enumerate()
                .find_map(|(i, (x, y))| difference(x, y, format!("{path}[{i}]"))),
            _ => (a != b).then(|| format!("{path}: {a} / {b}")),
        }
    }

    /// A class string on one of tarve's components lands where the literal `view!` folds into its
    /// `style` does, as TSX's `jsx` folds it: with the style, also where the style goes to another
    /// part, over that part's look and under the style.
    #[test]
    fn a_literal_class_is_the_string_it_spells() {
        let mut differ = Vec::new();
        macro_rules! same {
            ($($tag:ident { $($props:tt)* })*) => {$(
                let literal = document(|| view! { <$tag id="c" className="p-2 bg-red-500" style={{ width: 300 }} $($props)* /> });
                let string = document(|| view! { <$tag id="c" className={String::from("p-2 bg-red-500")} style={{ width: 300 }} $($props)* /> });
                if let Some(at) = difference(&literal, &string, String::new()) {
                    differ.push(format!("{} with a style: {at}", stringify!($tag)));
                }
                let literal = document(|| view! { <$tag id="c" class="p-2 bg-red-500" $($props)* /> });
                let string = document(|| view! { <$tag id="c" class={String::from("p-2 bg-red-500")} $($props)* /> });
                if let Some(at) = difference(&literal, &string, String::new()) {
                    differ.push(format!("{} alone: {at}", stringify!($tag)));
                }
            )*};
        }
        same! {
            Alert {}
            AlertDialog { open={true} title="T" }
            Attachment { name="a.pdf" }
            Avatar {}
            Badge {}
            Breadcrumb { items={[{ label: "A" }, { label: "B" }]} }
            Bubble {}
            Button {}
            Card { title="T" }
            Checkbox { checked={true} label="x" }
            Collapsible { open={true} trigger="T" }
            CommandPalette { open={true} items={[]} }
            ContextMenu { open={true} items={[]} trigger="T" }
            Dialog { open={true} }
            Drawer { open={true} }
            DropdownMenu { open={true} items={[]} trigger="T" }
            Empty { title="T" }
            Field {}
            Flyout { open={true} anchor="A" }
            HoverCard { open={true} trigger="T" }
            Input {}
            InputGroup {}
            Item { title="T" }
            Kbd {}
            Label {}
            Marker {}
            Message {}
            Modal { open={true} }
            Popover { open={true} trigger="T" }
            Progress { value={1} }
            Row {}
            Select { options={[]} }
            Sheet { open={true} }
            Switch { checked={true} label="x" }
            Text {}
            TextArea {}
            TitleBar {}
            Toast { title="T" }
            Toggle { pressed={false} }
            Tooltip { open={true} trigger="T" content="C" }
        }
        assert!(
            differ.is_empty(),
            "a literal class lands elsewhere than its string on {differ:?}"
        );
    }

    #[component]
    fn Among(children: Children) -> impl View {
        view! { <Column><Text>"before"</Text>{children}<Text>"after"</Text></Column> }
    }

    #[component]
    fn AmongBuilt(children: Children) -> impl View {
        view! { <Column><Text>"before"</Text>{children.build()}<Text>"after"</Text></Column> }
    }

    #[component]
    fn Alone(children: Children) -> impl View {
        view! { {children} }
    }

    #[component]
    fn OnlyChild(children: Children) -> impl View {
        view! { <Column>{children}</Column> }
    }

    #[component]
    fn AndAnd(on: bool, children: Children) -> impl View {
        view! { <Column>{on && children}</Column> }
    }

    #[component]
    fn Ternary(on: bool, children: Children) -> impl View {
        view! { <Column>{on ? children : <Text>"off"</Text>}</Column> }
    }

    #[component]
    fn IfElse(on: bool, children: Children) -> impl View {
        view! { <Column>{if on { Some(children) } else { None }}</Column> }
    }

    #[component]
    fn PassedOn(children: Children) -> impl View {
        view! { <Card title="T"><Among>{children}</Among></Card> }
    }

    #[component]
    fn InFragment(children: Children) -> impl View {
        view! { <Column><><Text>"a"</Text>{children}</></Column> }
    }

    #[component]
    fn InFragmentTag(children: Children) -> impl View {
        view! { <Column><Fragment><Text>"a"</Text>{children}</Fragment></Column> }
    }

    /// `{children}` puts a component's children where TSX's `{children}` does: among other
    /// children, alone, in a conditional, passed on to another component, in a fragment.
    #[test]
    fn children_go_where_they_are_written() {
        let mut differ = Vec::new();
        macro_rules! same {
            ($($form:literal: { $($with:tt)* } is { $($inline:tt)* })*) => {$(
                let with = document(|| view! { $($with)* });
                let inline = document(|| view! { $($inline)* });
                if let Some(at) = difference(&with, &inline, String::new()) {
                    differ.push(format!("{}: {at}", $form));
                }
            )*};
        }
        same! {
            "among others": { <Among><Text>"kid"</Text><input /></Among> }
                is { <Column><Text>"before"</Text><Text>"kid"</Text><input /><Text>"after"</Text></Column> }
            "as children.build()": { <Among><Text>"kid"</Text></Among> } is { <AmongBuilt><Text>"kid"</Text></AmongBuilt> }
            "alone": { <Column><Alone><Text>"kid"</Text><Text>"two"</Text></Alone></Column> }
                is { <Column><Text>"kid"</Text><Text>"two"</Text></Column> }
            "only child": { <OnlyChild><Text>"kid"</Text></OnlyChild> } is { <Column><Text>"kid"</Text></Column> }
            "&& shown": { <AndAnd on={true}><Text>"kid"</Text></AndAnd> } is { <Column><Text>"kid"</Text></Column> }
            "&& hidden": { <AndAnd on={false}><Text>"kid"</Text></AndAnd> } is { <Column></Column> }
            "?: shown": { <Ternary on={true}><Text>"kid"</Text></Ternary> } is { <Column><Text>"kid"</Text></Column> }
            "?: other": { <Ternary on={false}><Text>"kid"</Text></Ternary> } is { <Column><Text>"off"</Text></Column> }
            "if shown": { <IfElse on={true}><Text>"kid"</Text></IfElse> } is { <Column><Text>"kid"</Text></Column> }
            "if hidden": { <IfElse on={false}><Text>"kid"</Text></IfElse> } is { <Column></Column> }
            "passed on": { <PassedOn><Text>"kid"</Text></PassedOn> }
                is { <Card title="T"><Column><Text>"before"</Text><Text>"kid"</Text><Text>"after"</Text></Column></Card> }
            "<>": { <InFragment><Text>"kid"</Text></InFragment> } is { <Column><Text>"a"</Text><Text>"kid"</Text></Column> }
            "<Fragment>": { <InFragmentTag><Text>"kid"</Text></InFragmentTag> }
                is { <Column><Text>"a"</Text><Text>"kid"</Text></Column> }
        }
        assert!(
            differ.is_empty(),
            "`{{children}}` shows elsewhere than written: {differ:#?}"
        );
    }

    thread_local! {
        static KID_BUILDS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    /// Counts its builds; its clicks show in its text.
    #[component]
    fn Kid() -> impl View {
        KID_BUILDS.with(|builds| builds.set(builds.get() + 1));
        let clicks = signal(0);
        view! { <Button onClick={move |_| clicks.update(|n| *n += 1)}>{move || clicks.get()}</Button> }
    }

    /// `content` in a region: what it shows, how many times the kid was built and whether it kept
    /// its native node, at mount, after a click on the kid and after the region runs again.
    fn steps(content: fn() -> Node) -> Vec<(serde_json::Value, u32, bool)> {
        KID_BUILDS.with(|builds| builds.set(0));
        let tick = std::rc::Rc::new(std::cell::Cell::new(None::<Signal<u32>>));
        let shared = tick.clone();
        let mut app = Headless::new(
            move || {
                let tick = signal(0);
                shared.set(Some(tick));
                view! { <Column>{move || { tick.get(); content() }}</Column> }
            },
            None,
        );
        let kid = app.id_at(&[0, 0, 1]).expect("the kid");
        let mut steps = Vec::new();
        let mut step = |app: &mut Headless| {
            let mut shown = app.document();
            strip_ids(&mut shown);
            steps.push((
                shown,
                KID_BUILDS.with(std::cell::Cell::get),
                app.id_at(&[0, 0, 1]).as_ref() == Some(&kid),
            ));
        };
        step(&mut app);
        app.fire(&[0, 0, 1], "onClick", &[])
            .expect("a click on the kid");
        step(&mut app);
        tick.get().expect("the tick").set(1);
        app.advance(std::time::Duration::ZERO);
        step(&mut app);
        steps
    }

    /// `{children}` builds them once where it stands, inside the component, as `children.build()`
    /// does: the same builds, state and native nodes when the region around runs again.
    #[test]
    fn children_build_once_and_reopen_as_children_build() {
        let written = steps(|| view! { <Among><Kid /></Among> });
        let built = steps(|| view! { <AmongBuilt><Kid /></AmongBuilt> });
        assert_eq!(written, built);
        assert_eq!(written[0].1, 1, "built once at mount");
        assert_eq!(
            written[1].0["root"]["children"][0]["children"][0]["children"][1]["text"], "1",
            "the click showed"
        );
    }
}
