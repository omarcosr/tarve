//! Intrinsic elements: what `<div>`, `<span>`, `<p>` name (`::tarve::elements::div`), each a
//! function of its `ElementProps`, ported from packages/core/src/html-elements.ts and the
//! reconciler.
//!
//! # Porting an element
//!
//! **File.** New elements go in files of their own in `src/elements/` (`form.rs` for `input`,
//! `textarea`, `select`…), and nothing else is edited: build.rs makes each file a module,
//! re-exports its public items from here (what `view!`'s `<input>` names) and lists its tags in
//! `TAGS` (`surface::describe`). `attrs`, `base` and `builder` are declared by hand below: shared
//! attribute definitions, the props every tag takes and the builder.
//!
//! **Elements whose children are markup's** are `intrinsic!` entries, each a tag, its function
//! and a `children` setter, one entry per line, the shared tables it takes after its kind:
//!
//! ```ignore
//! crate::elements::intrinsic! {
//!     /// A section of a page.
//!     section: Section = Kind::block("section", "view"), [HTML, SHORTHANDS];
//! }
//! impl Html for Section {}
//! impl Shorthands for Section {}
//! ```
//!
//! html.rs holds `div`, the texts (`span`, `p`, `pre`, headings) and the phrasing elements
//! (`strong`, `code`…, `Kind::phrasing`): `Html` gives `dir`, `TextElement` `size`, `weight` and
//! `color`, `Shorthands` (components' layout.rs) `gap`, `padding`, `flex`, `align` and `justify`.
//!
//! An element with props of its own is a `tag!` with its function and a `props!` block on
//! `ElementProps<ItsTag>` (see components/mod.rs for the shape, `Kind`'s hooks and attributes).
//! Its own setters take TSX names (`#[allow(non_snake_case)]` is applied); a name Rust cannot
//! spell gets `@"tsx-name"` before it. Per-element host keys (an image's `objectFit`, a range
//! input's colours) go through `tarve_style::host` in the element's `Kind::prepare`; `overflow`
//! (a `div` or a block made a scroll area) in its `Kind::overflow` and `Kind::scroll_box` (the
//! element around it, a table's column, by `Kind::scroll_holder`; `scroll_area`). Defaults a
//! `Kind::prepare` places under the folded style go through `style::under`, which keeps the sides
//! logical keys wrote. A prop taking an object literal is marked with its options type
//! (`{object: AriaOptions}`, `{list: SelectOption}`; see `components`' guide, "Object props").
//!
//! **Tests and parity** as for components: a `#[cfg(test)]` module in the file over
//! `tarve::testing::Headless`, and the element's fixture in rust/parity/fixtures/elements, compared
//! with `TARVE_PARITY_FIXTURES=section,strong cargo test --manifest-path rust/Cargo.toml -p
//! tarve-parity`.
pub(crate) mod attrs;
mod base;
mod builder;

pub use crate::dom::attr::AttrValue;
pub use base::{
    AccessibleNodeOptions, AriaOptions, ClientLineOptions, ClientRectOptions,
    ClientSelectionOptions, ControlProps, HighlightOptions, HighlightRange, MotionFrom,
    MotionTransform, MotionWaitProps, TextClientOptions, TransformOptions,
};
pub(crate) use base::{
    CONTROL, MOTION_FROM, MOTION_WAIT, PORTAL, ROVING_GROUP, group_members, roves, roving_group,
};
pub use builder::{Attributes, ElementProps, Tag};

// Every other file of this folder: its module, its public items, its tags (`TAGS`); see build.rs.
include!(concat!(env!("OUT_DIR"), "/elements.rs"));

/// Declares a tag type: the element `Kind` it makes, its props tables (`COMMON`, `BASE` and
/// `ARIA`, which every tag takes, then its own) as `surface::describe` lists them under `$tsx`,
/// and what its builder holds beside the element (`state = ModalState`; `()` without).
macro_rules! tag {
    ($tag:ident, $tsx:expr, $kind:expr, [$($table:ident),*]) => {
        $crate::elements::tag!($tag, $tsx, $kind, [$($table),*], state = ());
    };
    ($tag:ident, $tsx:expr, $kind:expr, [$($table:ident),*], form_control) => {
        $crate::elements::tag!($tag, $tsx, $kind, [$($table),*], state = (), form_control);
    };
    ($tag:ident, $tsx:expr, $kind:expr, [$($table:ident),*], state = $state:ty) => {
        $crate::elements::tag!(@impl $tag, $tsx, $kind, [$($table),*], $state, false);
    };
    ($tag:ident, $tsx:expr, $kind:expr, [$($table:ident),*], state = $state:ty, form_control) => {
        $crate::elements::tag!(@impl $tag, $tsx, $kind, [$($table),*], $state, true);
    };
    (@impl $tag:ident, $tsx:expr, $kind:expr, [$($table:ident),*], $state:ty, $form:literal) => {
        #[doc(hidden)]
        pub struct $tag;

        impl $crate::elements::Tag for $tag {
            type State = $state;
            const FORM_CONTROL: bool = $form;

            fn kind() -> &'static $crate::dom::kind::Kind {
                static KIND: $crate::dom::kind::Kind = $kind;
                &KIND
            }

            const INFO: &'static $crate::surface::TagInfo = &$crate::surface::TagInfo {
                name: $tsx,
                props: &[
                    $crate::elements::ElementProps::<$tag>::COMMON,
                    $crate::elements::ElementProps::<$tag>::BASE,
                    $crate::elements::ElementProps::<$tag>::ARIA,
                    $($crate::elements::ElementProps::<$tag>::$table),*
                ],
            };
        }
    };
}
pub(crate) use tag;

/// Intrinsic elements whose children are built by the markup (`.children((a, b))`): each gets its
/// tag type, its function and its `children` setter; tables of shared props it takes (`HTML`,
/// `TEXT_ELEMENT`, which its tag's trait impls give it) may follow its kind for `describe`.
macro_rules! intrinsic {
    ($($(#[$meta:meta])* $name:ident: $tag:ident = $kind:expr $(, [$($table:ident),*])?;)*) => {$(
        $crate::elements::tag!($tag, stringify!($name), $kind, [$($($table,)*)? CHILDREN]);

        $(#[$meta])*
        pub fn $name(props: $crate::elements::ElementProps<$tag>) -> $crate::dom::Node {
            props.into_node()
        }

        $crate::surface::props! {
            impl $crate::elements::ElementProps<$tag> => CHILDREN {
                pub fn children(self, children: impl $crate::view::View) -> Self {
                    self.eager_children(children)
                }
            }
        }
    )*};
}
pub(crate) use intrinsic;
