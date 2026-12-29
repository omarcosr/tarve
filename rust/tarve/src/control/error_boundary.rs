//! `<ErrorBoundary fallback>`: a panic while its children build, or in their effects, cleanups
//! and mounts later, takes their subtree away (disposed) and shows the fallback in its place;
//! the rest of the app keeps running. Panics after the first are absorbed until the fallback
//! shows; one of the fallback goes to the boundary around it. Handler panics are not caught (the
//! tree is unchanged by them): they go to the app's `on_error`.
use crate::dom::Node;
use crate::props::{Build, ChildrenFn, Props};
use crate::reactive::{Owner, Panic, signal};
#[cfg(feature = "testing")]
use crate::surface::TagInfo;
use crate::view::{View, dynamic_region};
use std::cell::Cell;
use std::rc::Rc;

/// What a boundary caught.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundaryError {
    pub message: String,
}

impl BoundaryError {
    pub(crate) fn from_panic(error: &Panic) -> Self {
        let message = error
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| error.downcast_ref::<&str>().map(|text| text.to_string()))
            .unwrap_or_else(|| "panic".to_string());
        Self { message }
    }
}

/// Builds the children again (the boundary's `reset`).
#[derive(Clone)]
pub struct Reset(Rc<dyn Fn()>);

impl Reset {
    pub fn reset(&self) {
        (self.0)();
    }
}

type OnError = Rc<dyn Fn(&BoundaryError)>;
type FallbackFn = Rc<dyn Fn(BoundaryError, Reset) -> Node>;

pub struct ErrorBoundaryProps {
    fallback: FallbackFn,
    on_error: Option<OnError>,
    children: ChildrenFn,
}

#[derive(Default)]
pub struct ErrorBoundaryBuilder {
    fallback: Option<FallbackFn>,
    on_error: Option<OnError>,
    children: Option<ChildrenFn>,
}

impl Props for ErrorBoundaryProps {
    type Builder = ErrorBoundaryBuilder;
    fn builder() -> ErrorBoundaryBuilder {
        ErrorBoundaryBuilder::default()
    }
}

impl crate::props::Keyed for ErrorBoundaryBuilder {}

crate::surface::props! {
    impl ErrorBoundaryBuilder => PROPS {
        /// What shows in place of the children: made from the error and a `Reset` each time it shows.
        pub fn fallback<V: View>(mut self, fallback: impl Fn(BoundaryError, Reset) -> V + 'static) -> Self {
            self.fallback = Some(Rc::new(move |error, reset| fallback(error, reset).into_node()));
            self
        }

        /// Hears each error it catches.
        pub fn onError(mut self, on_error: impl Fn(&BoundaryError) + 'static) -> Self {
            self.on_error = Some(Rc::new(on_error));
            self
        }

        pub fn children<V: View>(mut self, children: impl Fn() -> V + 'static) -> Self {
            self.children = Some(ChildrenFn::new(children));
            self
        }
    }
}

/// Its surface (`components::TAGS`): it builds no element of its own.
#[cfg(feature = "testing")]
pub(crate) const INFO: &TagInfo = &TagInfo {
    name: "ErrorBoundary",
    props: &[ErrorBoundaryBuilder::PROPS],
};

impl Build for ErrorBoundaryBuilder {
    type Output = ErrorBoundaryProps;
    fn build(self) -> ErrorBoundaryProps {
        ErrorBoundaryProps {
            fallback: self
                .fallback
                .expect("tarve: <ErrorBoundary> needs a `fallback`"),
            on_error: self.on_error,
            children: self
                .children
                .expect("tarve: <ErrorBoundary> needs children"),
        }
    }
}

#[allow(non_snake_case)]
pub fn ErrorBoundary(props: ErrorBoundaryProps) -> Node {
    if cfg!(panic = "abort") {
        catches_nothing();
    }
    let ErrorBoundaryProps {
        fallback,
        on_error,
        children,
    } = props;
    let failure = signal(None::<BoundaryError>);
    let showing_fallback = Rc::new(Cell::new(false));
    let reset = Reset(Rc::new(move || failure.set(None)));
    let catching = {
        let showing_fallback = showing_fallback.clone();
        let on_error = on_error.clone();
        move |error: &Panic| {
            if showing_fallback.get() {
                return false;
            }
            if failure.with_untracked(Option::is_none) {
                let caught = BoundaryError::from_panic(error);
                if let Some(on_error) = &on_error {
                    on_error(&caught);
                }
                failure.set(Some(caught));
            }
            true
        }
    };
    let catching = Rc::new(catching);
    let catch_build = catching.clone();
    let (node, region) = dynamic_region(move || match failure.get() {
        Some(error) => {
            showing_fallback.set(true);
            fallback(error, reset.clone())
        }
        None => {
            showing_fallback.set(false);
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| children.build())) {
                Ok(node) => node,
                Err(error) => {
                    // The children's first build panicked: the effect runs again with the fallback.
                    catch_build(&error);
                    Node::empty()
                }
            }
        }
    });
    Owner { id: region.id() }.on_error(move |error| catching(error));
    node
}

/// Built with `panic = "abort"`, a panic ends the process before any boundary hears of it.
#[cold]
fn catches_nothing() {
    static TOLD: std::sync::Once = std::sync::Once::new();
    TOLD.call_once(|| {
        eprintln!(
            "tarve: <ErrorBoundary> catches nothing in this build (panic = \"abort\" in the Cargo profile): a panic in its children ends the app"
        );
    });
}
