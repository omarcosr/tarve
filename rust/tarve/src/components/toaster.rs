//! `<Toaster toasts position onDismiss>` (packages/core/src/extra-controls.ts): the toasts the app
//! holds, stacked in a corner of the window above everything; the app removes one in `onDismiss`.
//!
//! `toast(title, options)` (packages/core/src/toast.ts) shows one without the app holding a list:
//! the app's window draws that queue in a Toaster of its own (`queue`), and each toast dismisses
//! itself after its `duration` on the app's clock (no work while it waits).
use super::toast::PressHandler;
use super::toast::{Toast, ToastAction, ToastProps};
use crate::dom::attr::AttrDef;
use crate::dom::kind::Kind;
use crate::dom::{D_STYLE, El, Node};
use crate::elements::{ElementProps, PORTAL, tag};
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::{Computed, Owner, Signal, computed, signal};
use crate::style::{Style, StyleKey};
use crate::surface::props;
use crate::timers::{Timer, set_timeout};
use crate::view::View;
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

crate::options! {
    /// One toast of a Toaster (`{ id: "saved", title: "Saved", variant: "success" }`).
    #[derive(Clone, Debug, PartialEq)]
    pub struct ToastItem {
        pub id: String,
        pub title: String,
        pub description: Option<String>,
        pub variant: Option<String>,
        pub action: Option<ToastAction> => ToastAction,
    }
}

/// What a Toaster's builder holds beside its element.
#[derive(Default)]
pub struct ToasterState {
    toasts: Option<Prop<Vec<ToastItem>>>,
    on_dismiss: Option<Callback<String>>,
}

static POSITION: AttrDef = AttrDef { name: "position", apply: |_, _| {} };

/// A column in its corner, above everything (extra-controls.ts `toasterPlacement`).
fn look(el: &El) -> Style {
    let position = el.attr(POSITION.name).map(|value| value.as_text().into_owned()).unwrap_or_default();
    let style = Style::new().with(StyleKey::Direction, "column").with(StyleKey::Gap, 8).with(StyleKey::Position, "absolute").with(StyleKey::ZIndex, 1000);
    let style = if position.starts_with("top") { style.with(StyleKey::Top, 16) } else { style.with(StyleKey::Bottom, 16) };
    if position.ends_with("left") { style.with(StyleKey::Left, 16) } else { style.with(StyleKey::Right, 16) }
}

tag!(ToasterTag, "Toaster", Kind { defaults: Some(look), ..Kind::block("Toaster", "column") }, [OWN], state = ToasterState);

pub type ToasterProps = ElementProps<ToasterTag>;

props! {
    impl ElementProps<ToasterTag> => OWN {
        /// The toasts, oldest first.
        {list: ToastItem}
        pub fn toasts(mut self, toasts: impl IntoProp<Prop<Vec<ToastItem>>>) -> Self {
            self.state.toasts = Some(toasts.into_prop());
            self
        }

        /// The corner they stack in (`bottom-right`).
        ["top-left", "top-right", "bottom-left", "bottom-right"]
        pub fn position(self, position: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&POSITION, position.into_prop(), D_STYLE);
            self
        }

        /// A toast's dismiss button was pressed: its id.
        pub fn onDismiss(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_dismiss = Some(Callback::new(f));
            self
        }

        /// It shows its toasts: children go nowhere, as in TSX.
        pub fn children<V: View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn Toaster(props: ToasterProps) -> Node {
    props.render(|root, state| {
        let ToasterState { toasts, on_dismiss } = state;
        root.attr(&PORTAL, Prop::Static(true));
        let dismiss = move |p: ToastProps| match on_dismiss.clone() {
            Some(on_dismiss) => p.onDismiss(move |id| on_dismiss.call(id)),
            None => p,
        };
        match Prop::given_or(toasts, Vec::new()) {
            Prop::Static(toasts) => {
                let built: Vec<Node> = toasts
                    .into_iter()
                    .map(|ToastItem { id, title, description, variant, action }| {
                        let dismiss = dismiss.clone();
                        create(Toast, move |p| {
                            let p = p.id(id).title(title).description(description.unwrap_or_default()).action(action);
                            dismiss(match variant {
                                Some(variant) => p.variant(variant),
                                None => p,
                            })
                        })
                    })
                    .collect();
                root.children(built);
            }
            Prop::Dynamic(read) => {
                let toasts = computed(move || read());
                let ids = computed(move || toasts.with(|toasts| toasts.iter().map(|item| item.id.clone()).collect::<Vec<_>>()));
                // Each toast is kept by its id while it shows, following what the list holds for it.
                root.children(move || {
                    ids.get()
                        .into_iter()
                        .map(|id| {
                            let dismiss = dismiss.clone();
                            create(Toast, move |p| {
                                let p = p.key(id.clone()).id(id.clone());
                                let p = p
                                    .title(field(toasts, &id, |item| item.title.clone()))
                                    .description(field(toasts, &id, |item| item.description.clone().unwrap_or_default()))
                                    .variant(field(toasts, &id, |item| item.variant.clone().unwrap_or_else(|| "default".to_string())))
                                    .action(field(toasts, &id, |item| item.action.clone()));
                                dismiss(p)
                            })
                        })
                        .collect::<Vec<_>>()
                });
            }
        }
        root.into_node()
    })
}

/// What `toasts` holds for the toast `id`, followed apart from the rest of the list.
fn field<T: Clone + Default + PartialEq + 'static>(toasts: Computed<Vec<ToastItem>>, id: &str, read: fn(&ToastItem) -> T) -> Prop<T> {
    let id = id.to_string();
    let value = computed(move || toasts.with(|toasts| toasts.iter().find(|item| item.id == id).map(read).unwrap_or_default()));
    Prop::Dynamic(Rc::new(move || value.get()))
}

/// The id of the Toaster an app's window draws `toast()`'s queue in.
pub const TOASTER_ID: &str = "tarve-toaster";

/// How long a toast shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ToastDuration {
    /// 4 s, 6 s for an `error`.
    #[default]
    Default,
    After(Duration),
    /// Until it is dismissed (TSX `null`).
    UntilDismissed,
}

impl IntoProp<ToastDuration> for Duration {
    fn into_prop(self) -> ToastDuration {
        ToastDuration::After(self)
    }
}

/// Milliseconds.
impl IntoProp<ToastDuration> for f64 {
    fn into_prop(self) -> ToastDuration {
        assert!(self.is_finite() && self >= 0.0, "toast duration must be a non-negative number of milliseconds or null");
        ToastDuration::After(Duration::from_secs_f64(self / 1000.0))
    }
}

/// Milliseconds.
impl IntoProp<ToastDuration> for i32 {
    fn into_prop(self) -> ToastDuration {
        f64::from(self).into_prop()
    }
}

crate::options! {
    /// What `toast()` takes beside the title (`ToastOptions::default().tone("error")`).
    #[derive(Clone, Debug, PartialEq)]
    pub struct ToastOptions {
        /// A second line under the title.
        pub description: Option<String>,
        /// `ok` (the success accent), `error` (the destructive one) or `default`.
        pub tone: String = "default".to_string(),
        /// 4 s by default, 6 s for an `error`; `ToastDuration::UntilDismissed` keeps it.
        pub duration: ToastDuration,
        /// One button; pressing it dismisses the toast too.
        pub action: Option<ToastAction> => ToastAction,
        /// Replaces the toast with this id while it shows (a progress message updated in place).
        pub id: Option<String>,
    }
}

/// What `toast()` returns: its id, and `dismiss` to take it away early.
#[derive(Clone, Debug, PartialEq)]
pub struct ToastHandle {
    pub id: String,
}

impl ToastHandle {
    pub fn dismiss(&self) {
        dismiss_toast(&self.id);
    }
}

/// `toast()`'s queue (toast.ts's module state).
struct Queue {
    shown: Vec<ToastItem>,
    position: String,
    next: u64,
    timers: FxHashMap<String, Timer>,
    /// Told when the queue changes: read by the window's Toaster.
    version: Option<Signal<u64>>,
    /// What the timers run under: no component's, so a toast outlives the one that showed it.
    owner: Option<Owner>,
}

thread_local! {
    static QUEUE: RefCell<Queue> = RefCell::new(Queue {
        shown: Vec::new(),
        position: "bottom-right".to_string(),
        next: 1,
        timers: FxHashMap::default(),
        version: None,
        owner: None,
    });
}

/// The queue changed: the window's Toaster follows.
fn changed() {
    let version = QUEUE.with(|queue| queue.borrow().version);
    if let Some(version) = version.filter(Signal::is_alive) {
        version.update(|version| *version += 1);
    }
}

/// Shows `title` in the app's window; the handle dismisses it early. App thread only.
pub fn toast(title: impl Into<String>, options: ToastOptions) -> ToastHandle {
    let ToastOptions { description, tone, duration, action, id } = options;
    let variant = match tone.as_str() {
        "default" => "default",
        "ok" => "success",
        "error" => "destructive",
        _ => panic!("Unknown toast tone: {tone}"),
    };
    let id = id.unwrap_or_else(|| {
        QUEUE.with(|queue| {
            let mut queue = queue.borrow_mut();
            queue.next += 1;
            format!("toast-{}", queue.next - 1)
        })
    });
    let action = action.map(|ToastAction { label, on_click }| {
        let id = id.clone();
        ToastAction {
            label,
            on_click: PressHandler::new(move || {
                dismiss_toast(&id);
                on_click.call();
            }),
        }
    });
    let item = ToastItem {
        id: id.clone(),
        title: title.into(),
        description: description.filter(|description| !description.is_empty()),
        variant: Some(variant.to_string()),
        action,
    };
    let delay = match duration {
        ToastDuration::Default => Some(Duration::from_millis(if tone == "error" { 6000 } else { 4000 })),
        ToastDuration::After(delay) => Some(delay),
        ToastDuration::UntilDismissed => None,
    };
    let (previous, owner) = QUEUE.with(|queue| {
        let mut queue = queue.borrow_mut();
        match queue.shown.iter_mut().find(|shown| shown.id == id) {
            Some(shown) => *shown = item,
            None => queue.shown.push(item),
        }
        let owner = *queue.owner.get_or_insert_with(Owner::root);
        (queue.timers.remove(&id), owner)
    });
    if let Some(previous) = previous {
        previous.cancel();
    }
    if let Some(delay) = delay {
        let expired = id.clone();
        let timer = owner.run(|| set_timeout(delay, move || dismiss_toast(&expired)));
        QUEUE.with(|queue| queue.borrow_mut().timers.insert(id.clone(), timer));
    }
    super::window::over_window(queue);
    changed();
    ToastHandle { id }
}

/// Removes a toast `toast()` shows; an unknown id is ignored.
pub fn dismiss_toast(id: &str) {
    let (timer, removed) = QUEUE.with(|queue| {
        let mut queue = queue.borrow_mut();
        let timer = queue.timers.remove(id);
        let count = queue.shown.len();
        queue.shown.retain(|item| item.id != id);
        (timer, queue.shown.len() != count)
    });
    if let Some(timer) = timer {
        timer.cancel();
    }
    if removed {
        changed();
    }
}

/// The corner `toast()`'s toasts stack in (`bottom-right` by default).
pub fn set_toast_position(position: impl Into<String>) {
    let position = position.into();
    let shown = QUEUE.with(|queue| {
        let mut queue = queue.borrow_mut();
        if queue.position == position {
            return None;
        }
        queue.position = position;
        Some(!queue.shown.is_empty())
    });
    if shown == Some(true) {
        changed();
    }
}

/// The toasts `toast()` shows now, oldest first.
pub fn active_toasts() -> Vec<ToastItem> {
    QUEUE.with(|queue| queue.borrow().shown.clone())
}

/// The Toaster drawing `toast()`'s queue over the app's window, while it holds any (toast.ts
/// `withToasts`).
pub(crate) fn queue() -> Node {
    let version = signal(0u64);
    QUEUE.with(|queue| queue.borrow_mut().version = Some(version));
    let read = move || {
        version.get();
        QUEUE.with(|queue| {
            let queue = queue.borrow();
            (queue.shown.clone(), queue.position.clone())
        })
    };
    let any = computed(move || !read().0.is_empty());
    (move || {
        any.get().then(|| {
            create(Toaster, move |p| {
                p.id(TOASTER_ID).toasts(move || read().0).position(move || read().1).onDismiss(|id: String| dismiss_toast(&id))
            })
        })
    })
    .into_node()
}

#[cfg(test)]
mod tests {
    use super::{ToastOptions, active_toasts, toast};
    use crate::prelude::*;
    use crate::testing::Headless;
    use std::time::Duration;

    #[test]
    fn a_toaster_stacks_its_toasts_in_its_corner() {
        let mut view = Headless::new(
            || view! { <Toaster id="toasts" position="top-left" toasts={[{ id: "t1", title: "Hello", variant: "success" }, { id: "t2", title: "Plain" }]} /> },
            None,
        );
        let document = view.document();
        let toaster = &document["root"]["children"][0];
        assert_eq!(toaster["style"]["top"], 16);
        assert_eq!(toaster["style"]["left"], 16);
        assert_eq!(toaster["children"][1]["id"], "t2");
    }

    #[test]
    fn its_props_follow_signals() {
        use super::ToastItem;
        use crate::components::sheet::assert_follows;
        let item = |id: &str| ToastItem::default().id(id).title(id);
        assert_follows(vec![item("a")], vec![item("a"), item("b")], |toasts| view! { <Toaster id="ts" toasts={toasts} /> });
        assert_follows(String::from("bottom-right"), String::from("top-left"), move |position| view! { <Toaster id="ts" position={position} toasts={vec![item("a")]} /> });
    }
    #[test]
    fn toast_shows_in_the_queue_until_its_time_is_up() {
        let mut view = Headless::new(|| view! { <Text>"app"</Text> }, None);
        let shown = |view: &mut Headless| view.document()["root"]["children"].as_array().map_or(0, Vec::len);
        assert_eq!(shown(&mut view), 1);
        let handle = toast("Saved", ToastOptions::default().description("All of it"));
        view.advance(Duration::ZERO);
        assert_eq!(shown(&mut view), 2);
        let document = view.document();
        let toaster = &document["root"]["children"][1];
        assert_eq!(toaster["id"], "tarve-toaster");
        assert_eq!(toaster["children"][0]["id"], handle.id);
        toast("Failed", ToastOptions::default().tone("error"));
        view.advance(Duration::from_millis(4000));
        assert_eq!(active_toasts().len(), 1, "the error stays 6 s");
        view.advance(Duration::from_millis(2000));
        assert!(active_toasts().is_empty());
        assert_eq!(shown(&mut view), 1);
    }

    #[test]
    fn a_toast_with_the_same_id_is_replaced() {
        let mut view = Headless::new(|| view! { <Text>"app"</Text> }, None);
        toast("Uploading", ToastOptions::default().id("upload").duration(super::ToastDuration::UntilDismissed));
        toast("Uploaded", ToastOptions::default().id("upload"));
        view.advance(Duration::ZERO);
        let toasts = active_toasts();
        assert_eq!(toasts.len(), 1);
        assert_eq!(toasts[0].title, "Uploaded");
        view.advance(Duration::from_millis(4000));
        assert!(active_toasts().is_empty());
    }
}
