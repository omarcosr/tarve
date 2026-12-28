//! `ElementProps<T>`, the builder of every element-backed tag (intrinsic elements and the
//! components that are one element, `Text`, `Button`, …): `Props::builder()` creates the element,
//! each setter writes it at once (a reactive value becomes one binding), and the tag's function
//! returns its node. Setters every tag takes are here; a tag's own are in its file, in a
//! `props!` block on `ElementProps<ItsTag>`.
use super::attrs;
use crate::dom::kind::Kind;
use crate::dom::{Element, Node};
use crate::event::*;
use crate::keyed;
use crate::props::{Build, IntoProp, Prop, Props};
use crate::reactive::untrack;
use crate::style::{ClassProp, StyleKey, StyleProp, StyleValue};
use crate::surface::{TagInfo, props};
use crate::view::View;
use std::hash::Hash;

/// What markup names (`div`, `Button`): the element kind it makes and its props tables.
pub trait Tag: 'static {
    /// What its builder holds besides the element (a composite component's props that are no
    /// attribute: `Modal`'s `footer`, `Select`'s `options`); `()` for most.
    type State: Default;
    #[doc(hidden)]
    fn kind() -> &'static Kind;
    #[doc(hidden)]
    const INFO: &'static TagInfo;
    /// A form control a disabled Field or InputGroup disables when written inside it
    /// (form-controls.ts `disableFormChild`: Input, Select, Checkbox, Switch, …).
    #[doc(hidden)]
    const FORM_CONTROL: bool = false;
}

/// The builder (and props) of an element-backed tag.
pub struct ElementProps<T: Tag> {
    el: Element,
    /// The tag's own props that are no attribute.
    pub(crate) state: T::State,
    /// A form control's `disabled` from the Fields written around it (`attrs::disabling`).
    inherited: Option<Prop<bool>>,
}

impl<T: Tag> Props for ElementProps<T> {
    type Builder = Self;
    const ELEMENT: bool = true;
    fn builder() -> Self {
        let inherited = if T::FORM_CONTROL {
            attrs::form_disabled()
        } else {
            None
        };
        let el = Element::new(T::kind());
        crate::rerun::element_made(el.key());
        Self {
            el,
            state: T::State::default(),
            inherited,
        }
    }
}

impl<T: Tag> Build for ElementProps<T> {
    type Output = Self;
    fn build(self) -> Self {
        self
    }
}

impl<T: Tag> crate::object::BuiltIn for ElementProps<T> {}

impl<T: Tag> ElementProps<T> {
    /// The element built.
    pub fn into_node(self) -> Node {
        self.render(|el, _| el.into_node())
    }

    /// What the tag builds from its element and state (a composite component's tree around its
    /// element). What it builds itself is no written child of a Field around it
    /// (`attrs::disabling` stops at it).
    pub(crate) fn render(self, render: impl FnOnce(Element, T::State) -> Node) -> Node {
        let Self {
            el,
            state,
            inherited,
        } = self;
        if let Some(inherited) = inherited {
            let own = attrs::take_disabled(el.key());
            el.attr(&attrs::DISABLED, own.or(inherited));
        }
        let node = attrs::within_none(|| render(el, state));
        // What a form control's tag built is that control inside a text, whatever it expanded to.
        if const { crate::compile::inline_control(T::INFO.name) } {
            crate::dom::with(|dom| {
                for &key in node.keys() {
                    if let Some(el) = dom.get_mut(key) {
                        el.flags |= crate::dom::CONTROL_TAG;
                    }
                }
            });
        }
        node
    }

    pub(crate) fn element(&self) -> &Element {
        &self.el
    }

    /// Always `false`: a region running again builds every tag again and the new run takes the
    /// last one's nodes over (`rerun`), so no tag is kept whole any more. Kept for the composites
    /// that still ask before building their children.
    pub(crate) fn is_kept(&self) -> bool {
        false
    }

    /// Children built by the markup already (an intrinsic element's).
    pub(crate) fn eager_children(self, children: impl View) -> Self {
        self.el.children(children);
        self
    }

    /// Rich text styling the element's value, laid out as runs over it (`Element::rich_text`; a
    /// textarea's `richText`).
    #[allow(dead_code)]
    pub(crate) fn rich_text(self, rich: impl View) -> Self {
        self.el.rich_text(rich);
        self
    }

    /// Children a component builds itself, once, untracked.
    pub(crate) fn lazy_children<V: View>(self, children: impl FnOnce() -> V) -> Self {
        let node = untrack(|| children().into_node());
        self.el.children(node);
        self
    }

    /// A prop that stands for a style key under the element's own style (`gap`, a Text's
    /// `size`): the style's own value for that key wins.
    pub(crate) fn style_key<V: Into<StyleValue> + 'static>(
        self,
        key: StyleKey,
        value: Prop<V>,
    ) -> Self {
        self.el.style_key(key, value);
        self
    }
}

props! {
    impl ElementProps<T> where [T: Tag] => COMMON {
        /// Its own style: a `Style`, `style!{ … }` (each reactive value bound on its own), or a
        /// whole style read again each time what it reads changes.
        pub fn style(self, style: impl IntoProp<StyleProp>) -> Self {
            self.el.style_prop(style.into_prop());
            self
        }

        /// Utility classes (`"flex gap-2 hover:bg-primary"`), under its own style.
        pub fn class(self, class: impl IntoProp<ClassProp>) -> Self {
            self.el.class(0, class.into_prop());
            self
        }

        /// Utility classes, after `class`'s.
        pub fn className(self, class: impl IntoProp<ClassProp>) -> Self {
            self.el.class(1, class.into_prop());
            self
        }

        /// The app's id for the element: its native node's id, which the app addresses it by
        /// (`tarve::send` a focus, a layout read, a capture; `labelledBy`). Fixed once it is made.
        pub fn id(self, id: impl IntoProp<Prop<String>>) -> Self {
            self.el.id(id.into_prop());
            self
        }

        /// Its identity among the tags written at the same place: when the region around it runs
        /// again, the one built with the same key takes over its native node and keeps its state,
        /// wherever it moved (`rerun`).
        pub fn key<K: Hash>(self, key: K) -> Self {
            crate::rerun::key(keyed::hash(&key));
            self
        }

        /// Props spread from a bag of this element's props (`{...attributes}`).
        pub fn spread(self, attributes: impl Into<Attributes<T>>) -> Self {
            attributes.into().0.into_iter().fold(self, |props, set| set(props))
        }

        pub fn disabled(self, disabled: impl IntoProp<Prop<bool>>) -> Self {
            self.el.attr(&attrs::DISABLED, disabled.into_prop());
            self
        }

        /// Takes keyboard focus (a box: without click activation).
        pub fn focusable(self, focusable: impl IntoProp<Prop<bool>>) -> Self {
            self.el.attr(&attrs::FOCUSABLE, focusable.into_prop());
            self
        }

        /// Focused when it first shows.
        pub fn autoFocus(self, auto_focus: impl IntoProp<Prop<bool>>) -> Self {
            self.el.attr(&attrs::AUTO_FOCUS, auto_focus.into_prop());
            self
        }

        /// Takes no pointer, focus or activation, with no change to how it looks.
        pub fn inert(self, inert: impl IntoProp<Prop<bool>>) -> Self {
            self.el.attr(&attrs::INERT, inert.into_prop());
            self
        }

        /// Drags the window.
        pub fn dragRegion(self, drag: impl IntoProp<Prop<bool>>) -> Self {
            self.el.attr(&attrs::DRAG_REGION, drag.into_prop());
            self
        }

        /// A press on it leaves keyboard focus where it is.
        pub fn keepFocus(self, keep: impl IntoProp<Prop<bool>>) -> Self {
            self.el.attr(&attrs::KEEP_FOCUS, keep.into_prop());
            self
        }

        /// What a press on it does to the window.
        ["minimize", "toggleMaximize", "toggleFullscreen", "close"]
        pub fn windowAction(self, action: impl IntoProp<Prop<String>>) -> Self {
            self.el.attr(&attrs::WINDOW_ACTION, action.into_prop());
            self
        }

        /// It can be dragged (`onDragStart`, `onDragMove`, `onDragEnd`).
        pub fn draggable(self, draggable: impl IntoProp<Prop<bool>>) -> Self {
            self.el.attr(&attrs::DRAGGABLE, draggable.into_prop());
            self
        }

        /// Dragged elements can be dropped on it (on by `onDrop`, `onDragEnter`, `onDragLeave`).
        pub fn dropTarget(self, target: impl IntoProp<Prop<bool>>) -> Self {
            self.el.attr(&attrs::DROP_TARGET, target.into_prop());
            self
        }

        /// Files from other apps can be dropped on it (on by its file drop handlers).
        pub fn fileDropTarget(self, target: impl IntoProp<Prop<bool>>) -> Self {
            self.el.attr(&attrs::FILE_DROP_TARGET, target.into_prop());
            self
        }

        /// A press and release on it (or Enter/Space while it has focus: `NO_POINTER`'s details).
        pub fn onClick(self, f: impl FnMut(PointerDetails) + 'static) -> Self {
            self.el.on(ON_CLICK, f);
            self
        }

        pub fn onDoubleClick(self, f: impl FnMut(PointerDetails) + 'static) -> Self {
            self.el.on(ON_DOUBLE_CLICK, f);
            self
        }

        pub fn onPointerDown(self, f: impl FnMut(PointerDetails) + 'static) -> Self {
            self.el.on(ON_POINTER_DOWN, f);
            self
        }

        pub fn onPointerUp(self, f: impl FnMut(PointerDetails) + 'static) -> Self {
            self.el.on(ON_POINTER_UP, f);
            self
        }

        pub fn onPointerCancel(self, f: impl FnMut(PointerDetails) + 'static) -> Self {
            self.el.on(ON_POINTER_CANCEL, f);
            self
        }

        /// The pointer moved over it, at this point of its box.
        pub fn onPointerMove(self, f: impl FnMut(Point) + 'static) -> Self {
            self.el.on(ON_POINTER_MOVE, f);
            self
        }

        pub fn onPointerLeave(self, mut f: impl FnMut() + 'static) -> Self {
            self.el.on(ON_POINTER_LEAVE, move |()| f());
            self
        }

        /// The pointer came over it (`true`) or left it.
        pub fn onHover(self, f: impl FnMut(bool) + 'static) -> Self {
            self.el.on(ON_HOVER, f);
            self
        }

        /// A wheel turn over it; `prevent_default` keeps it from scrolling.
        pub fn onWheel(self, f: impl FnMut(&Wheel) + 'static) -> Self {
            self.el.on_ref(ON_WHEEL, f);
            self
        }

        /// A context menu asked for over it; `prevent_default` keeps the built-in edit menu shut.
        pub fn onContextMenu(self, f: impl FnMut(&ContextMenu) + 'static) -> Self {
            self.el.on_ref(ON_CONTEXT_MENU, f);
            self
        }

        pub fn onLongPress(self, mut f: impl FnMut() + 'static) -> Self {
            self.el.on(ON_LONG_PRESS, move |()| f());
            self
        }

        pub fn onPinch(self, f: impl FnMut(Pinch) + 'static) -> Self {
            self.el.on(ON_PINCH, f);
            self
        }

        /// A press outside it.
        pub fn onOutsideClick(self, mut f: impl FnMut() + 'static) -> Self {
            self.el.on(ON_OUTSIDE_CLICK, move |()| f());
            self
        }

        pub fn onFocus(self, mut f: impl FnMut() + 'static) -> Self {
            self.el.on(ON_FOCUS, move |()| f());
            self
        }

        pub fn onBlur(self, mut f: impl FnMut() + 'static) -> Self {
            self.el.on(ON_BLUR, move |()| f());
            self
        }

        /// Focus came into it or something in it.
        pub fn onFocusEnter(self, f: impl FnMut(FocusWithin) + 'static) -> Self {
            self.el.on(ON_FOCUS_ENTER, f);
            self
        }

        /// Focus left it and everything in it.
        pub fn onFocusLeave(self, f: impl FnMut(FocusWithin) + 'static) -> Self {
            self.el.on(ON_FOCUS_LEAVE, f);
            self
        }

        /// Each named key pressed while it has focus.
        pub fn onKeyDown(self, f: impl FnMut(String) + 'static) -> Self {
            self.el.on(ON_KEY_DOWN, f);
            self
        }

        /// Escape: while it has focus (a field, a `focusable` box), else as the topmost overlay's
        /// close.
        pub fn onEscape(self, mut f: impl FnMut() + 'static) -> Self {
            self.el.on(ON_ESCAPE, move |()| f());
            self
        }

        /// Text typed in a collection holding focus, and the item it names.
        pub fn onTypeAhead(self, f: impl FnMut(TypeAhead) + 'static) -> Self {
            self.el.on(ON_TYPE_AHEAD, f);
            self
        }

        /// Its size changed.
        pub fn onSize(self, f: impl FnMut(SizeEvent) + 'static) -> Self {
            self.el.on(ON_SIZE, f);
            self
        }

        /// A drag of it began, from this point of its box.
        pub fn onDragStart(self, f: impl FnMut(Point) + 'static) -> Self {
            self.el.on(ON_DRAG_START, f);
            self
        }

        pub fn onDragMove(self, f: impl FnMut(DragMove) + 'static) -> Self {
            self.el.on(ON_DRAG_MOVE, f);
            self
        }

        pub fn onDragEnd(self, f: impl FnMut(DragEnd) + 'static) -> Self {
            self.el.on(ON_DRAG_END, f);
            self
        }

        /// A dragged element (its id) came over it.
        pub fn onDragEnter(self, f: impl FnMut(String) + 'static) -> Self {
            self.el.on(ON_DRAG_ENTER, f);
            self
        }

        /// A dragged element (its id) left it.
        pub fn onDragLeave(self, f: impl FnMut(String) + 'static) -> Self {
            self.el.on(ON_DRAG_LEAVE, f);
            self
        }

        pub fn onDrop(self, f: impl FnMut(DropEvent) + 'static) -> Self {
            self.el.on(ON_DROP, f);
            self
        }

        /// Files dragged from another app came over it.
        pub fn onFileDragEnter(self, f: impl FnMut(Vec<String>) + 'static) -> Self {
            self.el.on(ON_FILE_DRAG_ENTER, f);
            self
        }

        pub fn onFileDragLeave(self, mut f: impl FnMut() + 'static) -> Self {
            self.el.on(ON_FILE_DRAG_LEAVE, move |()| f());
            self
        }

        pub fn onFileDrop(self, f: impl FnMut(FileDrop) + 'static) -> Self {
            self.el.on(ON_FILE_DROP, f);
            self
        }

        /// Data dragged from another app came over it.
        pub fn onDataDragEnter(self, f: impl FnMut(DataDragEnter) + 'static) -> Self {
            // A handler makes it a data drop target (`dataDropTarget`).
            tarve_native::host::install_image_codecs();
            self.el.on(ON_DATA_DRAG_ENTER, f);
            self
        }

        pub fn onDataDragOver(self, f: impl FnMut(Point) + 'static) -> Self {
            tarve_native::host::install_image_codecs();
            self.el.on(ON_DATA_DRAG_OVER, f);
            self
        }

        pub fn onDataDragLeave(self, mut f: impl FnMut() + 'static) -> Self {
            tarve_native::host::install_image_codecs();
            self.el.on(ON_DATA_DRAG_LEAVE, move |()| f());
            self
        }

        pub fn onDataDrop(self, f: impl FnMut(DataDrop) + 'static) -> Self {
            tarve_native::host::install_image_codecs();
            self.el.on(ON_DATA_DROP, f);
            self
        }

        /// A transition of one of its properties arrived.
        pub fn onTransitionEnd(self, f: impl FnMut(MotionComplete) + 'static) -> Self {
            self.el.on(ON_TRANSITION_END, f);
            self
        }

        pub fn onMotionSettled(self, f: impl FnMut(MotionSettled) + 'static) -> Self {
            self.el.on(ON_MOTION_SETTLED, f);
            self
        }

        /// Assistive technology asked one of its actions.
        pub fn onAccessibleAction(self, f: impl FnMut(AccessibleAction) + 'static) -> Self {
            self.el.on(ON_ACCESSIBLE_ACTION, f);
            self
        }

        /// Text typed into it as a text client.
        pub fn onTextInput(self, f: impl FnMut(TextEntry) + 'static) -> Self {
            self.el.on(ON_TEXT_INPUT, f);
            self
        }

        /// Its IME composition as a text client (`text` empty once it ends).
        pub fn onComposition(self, f: impl FnMut(Composition) + 'static) -> Self {
            self.el.on(ON_COMPOSITION, f);
            self
        }

        /// An editing command for it as a text client.
        pub fn onTextCommand(self, f: impl FnMut(TextCommand) + 'static) -> Self {
            self.el.on(ON_TEXT_COMMAND, f);
            self
        }

        /// A raw key for it as a text client.
        pub fn onTextKey(self, f: impl FnMut(TextKey) + 'static) -> Self {
            self.el.on(ON_TEXT_KEY, f);
            self
        }
    }
}

/// A bag of an element's props, spread onto it (TSX `{...props}`): any prop the element takes, as
/// the setters that write them. `Attributes::from(|p| p.id("save").onClick(…))`, or a closure
/// where `spread` takes one.
pub struct Attributes<T: Tag>(Vec<SetProps<T>>);

/// One prop setter of an `Attributes` bag.
type SetProps<T> = Box<dyn FnOnce(ElementProps<T>) -> ElementProps<T>>;

impl<T: Tag> Attributes<T> {
    pub fn new() -> Self {
        Self(Vec::new())
    }

    /// These props, then the ones `set` writes (later ones win, as in TSX).
    pub fn with(mut self, set: impl FnOnce(ElementProps<T>) -> ElementProps<T> + 'static) -> Self {
        self.0.push(Box::new(set));
        self
    }

    /// These props, then `other`'s.
    pub fn extend(mut self, other: Attributes<T>) -> Self {
        self.0.extend(other.0);
        self
    }
}

impl<T: Tag> Default for Attributes<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Tag, F: FnOnce(ElementProps<T>) -> ElementProps<T> + 'static> From<F> for Attributes<T> {
    fn from(set: F) -> Self {
        Self::new().with(set)
    }
}
