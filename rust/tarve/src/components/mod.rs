//! Components markup names by their TSX names (`<Button>`, `<Select>`), each ported from
//! packages/core/src and checked against it by rust/parity.
//!
//! # Porting a component
//!
//! **File.** One file per component, `src/components/<snake_name>.rs`, and nothing else to edit:
//! build.rs makes every file of this folder a module, re-exports its public items from here (so
//! `tarve::prelude::*` and `view!` see `Name` and `NameProps`) and lists every tag the file declares
//! in `TAGS` (`surface::describe`, which rust/parity/coverage.ts reads). Only the shared helpers are
//! declared by hand below (`glass`, `window`); a file declared here is not registered again.
//! Helpers of one component stay private to its file; reach another file's crate items by path
//! (`super::glass::control`).
//!
//! **One element.** A component that is one native node (or whose props are one node's, the
//! tree around it built by the component) is a tag:
//!
//! ```ignore
//! tag!(BadgeTag, "Badge", Kind { defaults: Some(look), ..Kind::block("Badge", "view") }, [OWN]);
//! pub type BadgeProps = ElementProps<BadgeTag>;
//! pub fn Badge(props: BadgeProps) -> Node { props.into_node() }
//! props! {
//!     impl ElementProps<BadgeTag> => OWN {
//!         ["default", "secondary"]                     // the literals a union prop takes
//!         pub fn variant(self, variant: impl IntoProp<Prop<String>>) -> Self {
//!             self.element().attr_marking(&VARIANT, variant.into_prop(), D_STYLE);
//!             self
//!         }
//!     }
//! }
//! ```
//!
//! Every tag also takes `COMMON` (`style`, `class`, `id`, `key`, `disabled`, the pointer, focus,
//! key and drag handlers), `BASE` (`role`, `aria`, `ref`, `control`, `portal`, `modal`,
//! `dismissOnOutside`, `motionFrom`, …) and `ARIA` (`aria-*`); `impl Container for BadgeTag {}` adds
//! `gap`, `padding`, `flex`, `align`, `justify` (`SHORTHANDS`) and `children` (`CONTAINER`), both
//! tables listed in its `tag!`. Its `Kind` says what the node is:
//! the native kind, `defaults` (its look under its own style, read from its attributes), `resolve`
//! (the native kind decided when first compiled), `prepare` (`tarve_style::host`'s steps for this
//! element: `div_overflow`, `image_fit`, `range_style`), `finish` (native node fields). An
//! attribute is an `AttrDef` whose `apply` writes the native node; `attr_marking(.., D_STYLE)` when
//! `defaults` reads it. A prop that is a style key under the element's own style is `style_key`.
//!
//! **Composite.** Props that are no attribute live in the tag's `state = BadgeState` (a `Default`
//! struct the setters fill); `props.render(|root, state| ..)` builds the tree around the element
//! and returns it (`Modal`, `Select`, `VirtualList` are the models). Put the element where TSX
//! spreads `...props`; when TSX passes on only some (`accessibleProps`), `dom.hand_over(root,
//! inner, filter)` moves those and drops the rest. What it reaches: the element's *attributes and
//! handlers* as they stand when it runs (call it after every setter, in `render`), and the later
//! writes of the reactive ones among them, which keep going where it sent them. Not the element's
//! style, classes or style-key props (they stay on `root`, as TSX's `jsx` makes classes style:
//! move them yourself, or read them with `watched`), nor an attribute set after it. An element expansion (an `<input type>` that becomes a Slider, a `<select>`, a `<progress>`)
//! must hand over or `take` what it passes on: copying values with `dom::with` loses reactive ones.
//! A form control a disabled Field disables (form-controls.ts `disableFormChild`) declares it in
//! its `tag!` (`.., [OWN], state = S, form_control`); a Field or InputGroup builds its written
//! children inside `attrs::disabling(disabled, || children.build())`: those controls, at any depth
//! of what is written there, are disabled while it is, over their own `disabled` (a Checkbox reads
//! the result with `watched` like its own prop). What a component builds itself is not written
//! there and keeps its own (as in TSX); `Children`, `ChildrenFn`, `For` rows and regions carry it.
//! Build inner nodes with the builders markup uses,
//! `create(Text, |p| p.size(14).children(move || label))`, or with `view!`. A generic component
//! (`VirtualList<T>`) writes its `Tag` impl by hand.
//!
//! **The element's own props.** A composite that builds from props its element holds (`disabled`,
//! `style.textDirection`, `style.foreground`, what its classes set) reads them with
//! `el.watched(El::is_disabled)` (or `dom::watched(key, read)`, any `Fn(&El) -> T`): a `Prop<T>`,
//! fixed when nothing reactive writes the element, else following it and changing only when the
//! value read changes. To pass a prop on instead of leaving it on the element (a popup's
//! `disabled` on its trigger, with the trigger's own), take it: `el.take(&DEF)` /
//! `attrs::take_disabled(key)` gives it as it was given, fixed or reactive, and stops it writing
//! the element. Never read them once with `dom::with`: a reactive prop would be lost.
//!
//! **Object props.** `view!` types an object literal at compile time: `glass={{ tint: "#f00a" }}`
//! is `p.__object::<{ key("glass") }, _>(|o| o.tint("#f00a"))`, so a misspelt member or a wrong
//! value is a compile error and nothing is built at run time but the options value. Declare the
//! options type once with `tarve::options!` (one field per TSX member, `read_only: bool as
//! readOnly` when Rust spells it otherwise, `= value` for a default other than `Default`'s): it
//! writes the setters, `spread`, `FromOptions` and a `Member` per member (a member whose type is
//! options takes a nested literal; `=> Inner` lists its members in `describe()`). Then mark the
//! prop's setter `{object: GlassOptions}`, or `{list: SelectOption}` for an array of literals
//! (`options={[{ value, label }]}` passes a `Vec<SelectOption>`); its setter must take that type
//! (`impl IntoProp<Prop<Glass>> for GlassOptions` when the prop holds another). A member that is
//! a string or an object (`easing: "easeOut"` or `{ type: "spring" }`) is an enum that is
//! `FromOptions` and takes the string through `IntoProp`. A type of another crate is wrapped:
//! `options! { pub struct AriaOptions(Aria) { .. } }`. A builder that is not `ElementProps` (a
//! component's own) implements `Member<{ key("name") }>` by hand. An app's own components use
//! `#[derive(Options)]` and `#[component]`, which write the same impls. A closure member is a
//! `Callback`.
//!
//! **State.** A component runs once: its signals, computeds and effects live as long as it does.
//! A prop is a `Prop<T>`, fixed or reactive: read it with `get()` inside a closure child, an
//! effect or a setter's closure to follow it. A value the parent may hold or the component keeps
//! is `state::Controllable` (`open`/`onOpenChange`); `use_id()` names a label or description for
//! `aria-labelledby`; `state::direction` and `logical_arrow` read right-to-left;
//! `typeahead::type_ahead_match` picks the item typed text names.
//!
//! **Events.** Handlers are setters (`onClick`), stored by their TSX names. A callback prop is a
//! `Callback<T>` (`onValueChange`). A handler the component needs on its element while the app may
//! set the same one goes through `Element::on_also`. App-wide: `on_event`, and
//! `use_hotkey(shortcut, while_modal, handler)` for as long as the owner lives; Escape reaches
//! `onEscape` of the focused field, else of the topmost overlay.
//!
//! **Popups and overlays.** `portal` draws a node above everything where it is laid out (a
//! `position: absolute` child of a `position: relative` box, `positionTryFallbacks: "flip-block"`
//! to flip it); `dismissOnOutside` with `onOutsideClick` closes it on a press elsewhere; `modal`
//! keeps keyboard focus inside and gives it back after; `autoFocus` focuses on show. Show one with
//! a closure child (`move || open.get().then(|| ..)`, rebuilt each time it opens) or keep it built
//! and attach it (`Modal`); `AnimatePresence` plays its exit. `ElementHandle` (`create_ref()`)
//! focuses, blurs, scrolls and measures (`measure`, answered on the app thread); `set_timeout`,
//! `set_interval` and `request_frame` run on the app thread without polling.
//!
//! **Lists.** In a closure child, `items.iter().map(|item| view! { <Row key={item.id}>…</Row> })`
//! keeps each row's element, native node and signals by its key when the closure runs again
//! (`tarve::keyed`; write `key` first). `For` keeps rows with owners of their own.
//!
//! **Tests.** In the component's file, a `#[cfg(test)]` module over `tarve::testing::Headless`:
//! `Headless::new(|| view! { <Badge>"New"</Badge> }, None)`, `.document()` (the scene document as
//! @tarve/core writes it), `.fire(&[0, 1], "onClick", &[])`, `.advance(Duration)` (timers and
//! frames on a virtual clock).
//!
//! **Parity.** Each component has a fixture in rust/parity/fixtures/components (its scenarios and
//! a sweep of every prop). After `bun rust/parity/generate.ts`, compile and compare one or more:
//!
//! ```text
//! TARVE_PARITY_FIXTURES=Badge,Select cargo test --manifest-path rust/Cargo.toml -p tarve-parity
//! ```
//!
//! (with a `CARGO_TARGET_DIR` of your own); rust/parity/compare.ts prints each scenario's first
//! difference with its path.
mod glass;
pub(crate) mod window;

pub use crate::control::{
    AnimatePresence, AnimatePresenceBuilder, AnimatePresenceProps, ErrorBoundary,
    ErrorBoundaryBuilder, ErrorBoundaryProps, For, ForBuilder, ForProps, Fragment, FragmentProps,
    FragmentPropsBuilder, Show, ShowBuilder, ShowProps,
};
pub use glass::{Glass, GlassAppearance, GlassOptions, GlassVariant, glass_lens};
pub use window::{Backdrop, CloseRequest, Window, WindowProps, WindowTag};

// Every other file of this folder: its module, its public items, its tags (`TAGS`); see build.rs.
include!(concat!(env!("OUT_DIR"), "/components.rs"));
