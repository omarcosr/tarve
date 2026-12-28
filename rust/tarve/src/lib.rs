//! Native UI for Rust: TSX markup (`view!`), signals, and Tarve's native renderer in the same
//! executable, with no protocol between them.
//!
//! A component runs once: building a view creates its elements in a retained arena, signals
//! change those elements in place, and after each event the elements that changed (and only
//! those) are compiled into native nodes and sent as one command. Nothing runs while the app is
//! idle: the app thread blocks on one channel that native events and posted work arrive on.
//!
//! Differs from TSX: `tw` takes one class string, where tailwind.ts `tw` takes several and skips falsy ones.
//!
//! ```no_run
//! #![allow(non_snake_case)]
//! use tarve::prelude::*;
//! fn App() -> impl View {
//!     let count = signal(0);
//!     view! {
//!         <div style="padding: 20px">
//!             <Text>{move || count.get()}</Text>
//!             <Button onClick={move |_| count.update(|v| *v += 1)}>"Incrementar"</Button>
//!         </div>
//!     }
//! }
//! fn main() { tarve::run(App) }
//! ```
//!
//! Data that changes under the same key just works, as in TSX: a list's items (`List`, `<For>`,
//! `Table`) are of a type that derives `Clone` and `PartialEq`, and a row whose item changed renders
//! again with it, keeping its native nodes, focus, typed text and its components' state; a row
//! whose item stayed is not touched, and `renderItem={|item| …}` or `{|item, _| …}` leaves a row
//! that only moves as it is. `<canvas onDraw>` draws with HTML's 2D context in Rust's names (`fill_rect`,
//! `set_fill_style`); [`asset!`] builds a file of the app into the executable, as an image's `src`.
//! Rust reads `//` as a comment, in markup text too: text holding it (a URL) goes in braces,
//! `{"https://…"}`.
//!
//! ```no_run
//! # #![allow(non_snake_case)]
//! # use tarve::prelude::*;
//! #[derive(Clone, PartialEq)]
//! struct Task { id: u32, title: String }
//!
//! fn Tasks() -> impl View {
//!     let tasks = signal(vec![Task { id: 1, title: "Write".into() }]);
//!     view! {
//!         <div>
//!             <List items={tasks} keyForItem={|task: &Task, _| task.id} renderItem={|task: Task, _| <Text>{task.title}</Text>} />
//!             <canvas width={40} height={20} onDraw={|ctx| ctx.fill_rect(0.0, 0.0, 40.0, 20.0)} />
//!             <Text>"Docs: "{"https://tarve.dev"}</Text>
//!         </div>
//!     }
//! }
//! # fn main() { tarve::run(Tasks) }
//! ```
//!
//! A region or a list row built again keeps each part's native nodes and state by the part's place
//! in the markup: the `{…}` child it is written in, then where each tag is written there. A part
//! built before the markup that shows it is told apart by the order it was built in instead: when
//! one built earlier is left out, the next takes over its nodes and state, and two keyed lists
//! built in `let`s share their keys. Write such a part inside its `{…}`, or as a component.
//!
//! Differs from TSX: a JSX element held in a variable is only a description there, told apart by
//! its place in the markup returned.
//!
//! ```no_run
//! # #![allow(non_snake_case)]
//! # use tarve::prelude::*;
//! fn field(value: &'static str) -> impl View {
//!     view! { <input defaultValue={value} /> }
//! }
//!
//! fn Form() -> impl View {
//!     let on = signal(true);
//!     // Not `let a = on.get().then(|| field("a")); let b = field("b");` then `{a}{b}`: `b` would
//!     // take over `a`'s field, typed text and all, when `a` goes.
//!     view! { <Column>{move || view! { <Row>{on.get().then(|| field("a"))}{field("b")}</Row> }}</Column> }
//! }
//! # fn main() { tarve::run(Form) }
//! ```

// `view!` expands to `::tarve::…` paths, inside this crate too.
extern crate self as tarve;

mod api;
mod app;
mod compile;
pub mod components;
mod control;
mod dom;
pub mod elements;
pub mod event;
#[cfg(feature = "hot")]
#[doc(hidden)]
pub mod hot;
pub mod hotkeys;
#[cfg(all(windows, feature = "installer"))]
mod installer;
pub mod keyed;
pub mod object;
mod props;
mod reactive;
pub mod refs;
mod rerun;
mod scheme;
pub mod state;
mod store;
pub mod style;
pub mod surface;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
#[cfg(test)]
mod tests;
pub mod text_search;
pub mod timers;
pub mod typeahead;
mod view;
#[cfg(feature = "testing")]
pub mod visual_testing;

pub use api::*;
pub use app::{
    App, AppError, AppOptions, Proxy, RunError, on_event, post, proxy, run, send, spawn,
};
pub use control::{BoundaryError, Fallback, IntoFallback, Reset};
pub use dom::Node;
pub use props::{
    Callback, Children, ChildrenFn, IntoProp, IntoPropValue, NoProps, Prop, PropRead, StandIn,
    markers,
};
pub use reactive::{
    Computed, Effect, Owner, Signal, batch, computed, effect, on_cleanup, on_mount,
    provide_context, signal, untrack, use_context,
};
pub use store::{Field, Store, store};
pub use style::{BoundStyle, IntoStyleValue, Style, StyleKey, StyleValue, Theme, ThemeChoice};
pub use tarve_macros::{Props, component, view};
/// Native's own types: the commands `send` takes (`host::Command::Focus { id, .. }`), the events
/// `on_event` hears.
pub use tarve_native::host;
pub use view::View;

/// What markup and apps use: `use tarve::prelude::*;`.
pub mod prelude {
    pub use crate::api::{ScrollAxis, ScrollToOptions};
    pub use crate::components::*;
    pub use crate::elements::{Attributes, ControlProps, MotionFrom, MotionWaitProps};
    pub use crate::event::{
        ContextMenu, DragEnd, DragMove, DropEvent, NO_POINTER, Pinch, Point, PointerDetails,
        ScrollPosition, SizeEvent, Wheel,
    };
    pub use crate::props::Keyed as _;
    pub use crate::refs::{ElementHandle, LayoutBox, NodeRef};
    pub use crate::state::{Controllable, Direction};
    pub use crate::store::{Field, Store};
    pub use crate::style::ThemeChoice;
    pub use crate::timers::Timer;
    pub use crate::view::View;
    pub use crate::{
        AppError, AppOptions, Callback, Children, ChildrenFn, Node, Prop, Props, Style, component,
        view,
    };

    crate::surface::exports! {
        functions {
            signal = crate::reactive::signal,
            computed = crate::reactive::computed,
            effect = crate::reactive::effect,
            batch = crate::reactive::batch,
            untrack = crate::reactive::untrack,
            on_cleanup = crate::reactive::on_cleanup,
            on_mount = crate::reactive::on_mount,
            provide_context = crate::reactive::provide_context,
            use_context = crate::reactive::use_context,
            store = crate::store::store,
            run = crate::app::run,
            post = crate::app::post,
            spawn = crate::app::spawn,
            proxy = crate::app::proxy,
            send = crate::app::send,
            on_event = crate::app::on_event,
            extend_tailwind = crate::style::extend_tailwind,
            create_ref = crate::refs::create_ref,
            set_timeout = crate::timers::set_timeout,
            set_interval = crate::timers::set_interval,
            request_frame = crate::timers::request_frame,
            use_hotkey = crate::hotkeys::use_hotkey,
            normalize_hotkey = crate::hotkeys::normalize_hotkey,
            use_id = crate::state::use_id,
            direction = crate::state::direction,
            provide_direction = crate::state::provide_direction,
            logical_arrow = crate::state::logical_arrow,
            type_ahead_match = crate::typeahead::type_ahead_match,
            toast = crate::components::toast,
            dismiss_toast = crate::components::dismiss_toast,
            set_toast_position = crate::components::set_toast_position,
            active_toasts = crate::components::active_toasts,
            clear_image_source_cache = crate::components::clear_image_source_cache,
            parse_subtitles = crate::elements::parse_subtitles,
            glass_chrome = crate::components::glass_surface::glass_chrome,
            glass_control = crate::components::glass_surface::glass_control,
            glass_ink = crate::components::glass_surface::glass_ink,
            glass_lens = crate::components::glass_lens,
            glass_popup = crate::components::glass_surface::glass_popup,
            glass_surface = crate::components::glass_surface::glass_surface,
            glass_wash = crate::components::glass_surface::glass_wash,
            hover_lens = crate::components::glass_surface::hover_lens,
            over = crate::components::glass_surface::over,
            resolve_glass = crate::components::glass_surface::resolve_glass,
            overflow_visible_count = crate::components::overflow::overflow_visible_count,
            render_direction = crate::state::direction,
            tw = tarve_style::classes::classes,
            find_ranges = crate::text_search::find_ranges,
            create_text_search_controller = crate::text_search::create_text_search_controller,
            color_scheme = crate::scheme::color_scheme,
            theme_color_scheme = tarve_style::theme::color_scheme,
            create_theme = tarve_style::theme::create_theme,
            expose = crate::refs::expose,
        }
        classes {
            Signal = crate::reactive::Signal,
            Computed = crate::reactive::Computed,
            Effect = crate::reactive::Effect,
            Owner = crate::reactive::Owner,
            App = crate::app::App,
            Theme = crate::style::Theme,
            TextLayout = crate::api::TextLayout,
            Path2D = crate::api::Path2D,
            Ref = crate::refs::Ref,
        }
        values {
            LIGHT_THEME = crate::style::LIGHT_THEME,
            DARK_THEME = crate::style::DARK_THEME,
            lightTheme = crate::style::LIGHT_THEME,
            darkTheme = crate::style::DARK_THEME,
            ACCENT_FALLBACK = tarve_style::theme::ACCENT_FALLBACK,
            button_variants = crate::style::button_variants,
            theme = crate::style::tokens,
        }
    }
}

/// What `view!`, `#[component]` and `#[derive(Props)]` expand to. Not for direct use.
#[doc(hidden)]
pub mod __private {
    pub use crate::components::{Container, Shorthands, TextEditing};
    pub use crate::dom::Node;
    pub use crate::dom::kind::Kind;
    #[cfg(feature = "hot")]
    pub use crate::hot;
    pub use crate::object::{
        Accepted, Arm, Built, BuiltIn, Field, FromList, FromMap, FromOptions, HasField, ListProp,
        MapEntries, MapProp, Member, ObjectExt, ObjectList, ObjectMap, ObjectProp, Refuse,
        RefuseApp, RefuseBuiltIn, Refused, RenderItemMember, StyleArg, StyleEntry, StyleOptions,
        key,
    };
    pub use crate::props::{
        Build, Callback, Children, ChildrenFn, Component, IntoProp, IntoPropValue, Keyed, NoProps,
        Prop, PropRead, Props, StandIn, create, create_at,
    };
    pub use crate::rerun::Slot;
    pub use crate::style::{
        BoundStyle, IntoStyleValue, StyleValueBuilder, alias as style_alias, key as style_key,
        keys as style_keys,
    };
    pub use crate::surface::{PropInfo, TagInfo};
    pub use crate::view::{Either, Markup, View};
    pub use crate::{
        __tarve_child as child, __tarve_create as create, __tarve_style as style,
        __tarve_style_value as style_value, __tarve_text as text,
    };
    pub use tarve_style;

    /// Literal text.
    pub fn text(text: &'static str) -> Node {
        crate::dom::text_node(std::borrow::Cow::Borrowed(text))
    }

    /// A component's children written as one string: one closure type for every tag that has them.
    pub fn text_children(text: &'static str) -> impl Fn() -> Node + Copy + 'static {
        move || self::text(text)
    }
}

/// `IntoProp<Prop<T>>` for types of the app, so a prop of one (`Prop<Filter>`) takes a plain value
/// as well as a signal or a closure: `tarve::prop_value!(Filter, Todo);`. (A blanket impl would
/// overlap the closure one; `#[derive(Prop)]` is to write this.)
#[macro_export]
macro_rules! prop_value {
    ($($type:ty),* $(,)?) => {$(
        impl $crate::IntoProp<$crate::Prop<$type>> for $type {
            fn into_prop(self) -> $crate::Prop<$type> {
                $crate::Prop::Static(self)
            }
        }
    )*};
}

/// `style_value!({ "top": t, "left": 1 })`, `style_value!([a, b])`: a style key's object or array
/// value whose members are not all literal (`view!` builds an all-literal one at compile time).
/// Each member is a style value of its own (a signal or a closure binds it), and the key it is set
/// under types it (`padding`'s sides, `radius`'s corners, a shadow, a transform).
#[doc(hidden)]
#[macro_export]
macro_rules! __tarve_style_value {
    ({ $($name:literal : $value:expr),* $(,)? }) => {
        $crate::__private::StyleValueBuilder::object()$(.member($name, $value))*
    };
    ([ $($value:expr),* $(,)? ]) => {
        $crate::__private::StyleValueBuilder::list()$(.item($value))*
    };
}

/// `create!(path, |p| p.prop(value)…)`: a component or element built with its props; the elements
/// one call site makes share what they compile to (`compile::site`).
#[cfg(not(feature = "hot"))]
#[doc(hidden)]
#[macro_export]
macro_rules! __tarve_create {
    ($component:expr, $set:expr, $place:literal $(,)?) => {
        $crate::__private::create_at($component, $set, $place)
    };
    ($component:expr, $set:expr $(,)?) => {
        $crate::__private::create_at($component, $set, 0)
    };
}

/// `create!(path, |p| p.prop(value)…)`: a component or element built with its props (under hot
/// reload a site keeps nothing: its markup changes as the app runs).
#[cfg(feature = "hot")]
#[doc(hidden)]
#[macro_export]
macro_rules! __tarve_create {
    ($component:expr, $set:expr $(, $place:literal)? $(,)?) => {
        $crate::__private::create($component, $set)
    };
}

/// `child!(expr)`: a child built now, in its own slot (`rerun::Slot`).
#[doc(hidden)]
#[macro_export]
macro_rules! __tarve_child {
    ($child:expr) => {{
        let slot = $crate::__private::Slot::open();
        let node = $crate::__private::View::into_node($child);
        ::core::mem::drop(slot);
        node
    }};
}

/// `text!("…")`: literal text.
#[doc(hidden)]
#[macro_export]
macro_rules! __tarve_text {
    ($text:literal) => {
        $crate::__private::text($text)
    };
}

/// `style!{ key: value, key: { … }, ..base }`: a `BoundStyle`, keys camelCase (checked at compile
/// time), each reactive value bound on its own.
#[doc(hidden)]
#[macro_export]
macro_rules! __tarve_style {
    (@key content) => {
        ::core::compile_error!("`content`: Tarve has no generated content: write the text as a child")
    };
    (@key backgroundImage) => {
        ::core::compile_error!("`backgroundImage`: Tarve draws no background image: put an `<Image fit=\"cover\">` first in the box, placed over it (`position: \"absolute\"`, `top: 0`, `left: 0`, `width: \"100%\"`, `height: \"100%\"`), or a gradient in `background`")
    };
    (@key backgroundSize) => {
        ::core::compile_error!("`backgroundSize`: Tarve draws no background image: put an `<Image fit=\"cover\">` first in the box, placed over it (`position: \"absolute\"`, `top: 0`, `left: 0`, `width: \"100%\"`, `height: \"100%\"`), or a gradient in `background`")
    };
    (@key animationName) => {
        ::core::compile_error!("`animationName`: Tarve runs no CSS animation: use the `animation` key's object (`animation: { from: { opacity: 0 }, to: { opacity: 1 }, duration: 300, iterations: \"infinite\" }`), `spin` (`animate-spin`), or `transition`")
    };
    (@key animationDuration) => {
        ::core::compile_error!("`animationDuration`: Tarve runs no CSS animation: use the `animation` key's object (`animation: { from: { opacity: 0 }, to: { opacity: 1 }, duration: 300, iterations: \"infinite\" }`), `spin` (`animate-spin`), or `transition`")
    };
    (@key animationDelay) => {
        ::core::compile_error!("`animationDelay`: Tarve runs no CSS animation: use the `animation` key's object (`animation: { from: { opacity: 0 }, to: { opacity: 1 }, duration: 300, iterations: \"infinite\" }`), `spin` (`animate-spin`), or `transition`")
    };
    (@key animationIterationCount) => {
        ::core::compile_error!("`animationIterationCount`: Tarve runs no CSS animation: use the `animation` key's object (`animation: { from: { opacity: 0 }, to: { opacity: 1 }, duration: 300, iterations: \"infinite\" }`), `spin` (`animate-spin`), or `transition`")
    };
    (@key animationDirection) => {
        ::core::compile_error!("`animationDirection`: Tarve runs no CSS animation: use the `animation` key's object (`animation: { from: { opacity: 0 }, to: { opacity: 1 }, duration: 300, iterations: \"infinite\" }`), `spin` (`animate-spin`), or `transition`")
    };
    (@key animationFillMode) => {
        ::core::compile_error!("`animationFillMode`: Tarve runs no CSS animation: use the `animation` key's object (`animation: { from: { opacity: 0 }, to: { opacity: 1 }, duration: 300, iterations: \"infinite\" }`), `spin` (`animate-spin`), or `transition`")
    };
    (@key animationTimingFunction) => {
        ::core::compile_error!("`animationTimingFunction`: Tarve runs no CSS animation: use the `animation` key's object (`animation: { from: { opacity: 0 }, to: { opacity: 1 }, duration: 300, iterations: \"infinite\" }`), `spin` (`animate-spin`), or `transition`")
    };
    (@key $key:ident) => {
        $crate::__private::style_keys::$key
    };
    (@entries $style:ident) => {};
    (@entries $style:ident .. $base:expr $(, $($rest:tt)*)?) => {
        $style = $style.spread($base);
        $($crate::__private::style!(@entries $style $($rest)*);)?
    };
    (@entries $style:ident $key:ident : { $($inner:tt)* } $(, $($rest:tt)*)?) => {
        $style = $style.set($crate::__private::style!(@key $key), $crate::__private::style!{ $($inner)* });
        $($crate::__private::style!(@entries $style $($rest)*);)?
    };
    (@entries $style:ident color : $value:expr $(, $($rest:tt)*)?) => {
        $crate::__private::style!(@alias $style Foreground same $value $(, $($rest)*)?);
    };
    (@entries $style:ident backgroundColor : $value:expr $(, $($rest:tt)*)?) => {
        $crate::__private::style!(@alias $style Background same $value $(, $($rest)*)?);
    };
    (@entries $style:ident borderRadius : $value:expr $(, $($rest:tt)*)?) => {
        $crate::__private::style!(@alias $style Radius same $value $(, $($rest)*)?);
    };
    (@entries $style:ident flexDirection : $value:expr $(, $($rest:tt)*)?) => {
        $crate::__private::style!(@alias $style Direction same $value $(, $($rest)*)?);
    };
    (@entries $style:ident gridAutoFlow : $value:expr $(, $($rest:tt)*)?) => {
        $crate::__private::style!(@alias $style AutoFlow same $value $(, $($rest)*)?);
    };
    (@entries $style:ident alignItems : $value:expr $(, $($rest:tt)*)?) => {
        $crate::__private::style!(@alias $style Align edge $value $(, $($rest)*)?);
    };
    (@entries $style:ident justifyContent : $value:expr $(, $($rest:tt)*)?) => {
        $crate::__private::style!(@alias $style Justify edge $value $(, $($rest)*)?);
    };
    (@entries $style:ident flexWrap : $value:expr $(, $($rest:tt)*)?) => {
        $crate::__private::style!(@alias $style Wrap wrap $value $(, $($rest)*)?);
    };
    (@alias $style:ident $key:ident $map:ident $value:expr $(, $($rest:tt)*)?) => {
        $style = $style.alias($crate::__private::tarve_style::StyleKey::$key, $crate::__private::style_alias::$map, $value);
        $($crate::__private::style!(@entries $style $($rest)*);)?
    };
    (@entries $style:ident $key:ident : move || $body:expr $(, $($rest:tt)*)?) => {
        $style = $style.bound($crate::__private::style!(@key $key), move || $body);
        $($crate::__private::style!(@entries $style $($rest)*);)?
    };
    (@entries $style:ident $key:ident : || $body:expr $(, $($rest:tt)*)?) => {
        $style = $style.bound($crate::__private::style!(@key $key), || $body);
        $($crate::__private::style!(@entries $style $($rest)*);)?
    };
    (@entries $style:ident $key:ident : $value:expr $(, $($rest:tt)*)?) => {
        $style = $style.set($crate::__private::style!(@key $key), $value);
        $($crate::__private::style!(@entries $style $($rest)*);)?
    };
    ($($entries:tt)*) => {{
        #[allow(unused_mut)]
        let mut style = $crate::__private::BoundStyle::new();
        $crate::__private::style!(@entries style $($entries)*);
        style
    }};
}
