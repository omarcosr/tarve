//! The attributes most elements share, as native node fields.
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::{self, Key};
use crate::props::Prop;
use std::cell::RefCell;
use tarve_native::host::Node as NativeNode;

fn nothing(_: &AttrValue, _: &mut NativeNode) {}

/// Focused when it first shows.
pub(crate) static AUTO_FOCUS: AttrDef = AttrDef {
    name: "autoFocus",
    apply: nothing,
};

/// A field whose value is what was typed in it, from a fixed default (`form::keep_text`): an
/// element taking its node over keeps that text (`Dom::take_over`).
pub(crate) static TYPED: AttrDef = AttrDef {
    name: "typed",
    apply: nothing,
};

pub(crate) static DISABLED: AttrDef = AttrDef {
    name: "disabled",
    apply: |value, node| node.disabled = value.as_bool(),
};

/// `dom::take` of `disabled`: the `disabled` element `key` was given, fixed or reactive (`false`
/// when none), no longer written on it.
pub(crate) fn take_disabled(key: Key) -> Prop<bool> {
    dom::take(key, &DISABLED).map_or(Prop::Static(false), |taken| {
        taken.map(|value| value.as_bool())
    })
}

thread_local! {
    /// The `disabled` of the Fields and InputGroups whose written children are being built.
    static FORM_DISABLED: RefCell<Option<Prop<bool>>> = const { RefCell::new(None) };
}

/// Builds `build` (a Field's or InputGroup's written children: form-controls.ts
/// `disableFormChild`) so that the form controls written in it (`Tag::FORM_CONTROL`), however
/// deep, are disabled while `disabled` is, over their own `disabled` and an enclosing Field's.
/// What a component builds itself is not written there: it stops at each component (the
/// children written inside one still get it, as `Children`, `ChildrenFn` and regions keep it).
#[allow(dead_code, reason = "Field and InputGroup (port-forms) call it")]
pub(crate) fn disabling<R>(disabled: Prop<bool>, build: impl FnOnce() -> R) -> R {
    if matches!(disabled, Prop::Static(false)) {
        return build();
    }
    let next = match form_disabled() {
        Some(outer) => outer.or(disabled),
        None => disabled,
    };
    within(Some(next), build)
}

/// The `disabled` of the Fields being built around here (`disabling`).
pub(crate) fn form_disabled() -> Option<Prop<bool>> {
    FORM_DISABLED.with(|scope| scope.borrow().clone())
}

/// Runs `build` with `scope` as what `form_disabled` gives, then the one before it again.
pub(crate) fn within<R>(scope: Option<Prop<bool>>, build: impl FnOnce() -> R) -> R {
    struct Restore(Option<Prop<bool>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let outer = self.0.take();
            FORM_DISABLED.with(|scope| *scope.borrow_mut() = outer);
        }
    }
    let _restore = Restore(FORM_DISABLED.with(|current| current.replace(scope)));
    build()
}

/// Runs what a component builds itself (`within` no Field), at the cost of one check otherwise.
pub(crate) fn within_none<R>(build: impl FnOnce() -> R) -> R {
    if FORM_DISABLED.with(|scope| scope.borrow().is_none()) {
        return build();
    }
    within(None, build)
}
pub(crate) static FOCUSABLE: AttrDef = AttrDef {
    name: "focusable",
    apply: |value, node| {
        node.focusable = value.as_bool();
        if value.as_bool()
            && matches!(
                node.kind_name(),
                "view" | "row" | "column" | "scroll" | "surface"
            )
        {
            node.focus_target = true;
        }
    },
};
pub(crate) static INERT: AttrDef = AttrDef {
    name: "inert",
    apply: |value, node| node.inert = value.as_bool(),
};
pub(crate) static DRAG_REGION: AttrDef = AttrDef {
    name: "dragRegion",
    apply: |value, node| node.drag_region = value.as_bool(),
};
pub(crate) static KEEP_FOCUS: AttrDef = AttrDef {
    name: "keepFocus",
    apply: |value, node| node.keep_focus = value.as_bool(),
};
pub(crate) static DRAGGABLE: AttrDef = AttrDef {
    name: "draggable",
    apply: |value, node| node.draggable = value.as_bool(),
};
pub(crate) static DROP_TARGET: AttrDef = AttrDef {
    name: "dropTarget",
    apply: |value, node| node.drop_target = value.as_bool(),
};
pub(crate) static FILE_DROP_TARGET: AttrDef = AttrDef {
    name: "fileDropTarget",
    apply: |value, node| node.file_drop_target = value.as_bool(),
};
pub(crate) static WINDOW_ACTION: AttrDef = AttrDef {
    name: "windowAction",
    apply: |value, node| node.extra_mut().window_action = value.as_text().into_owned(),
};
