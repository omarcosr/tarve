//! The parity crate's only contact with the runtime: render a view headless to its document, fire a
//! handler of the node at a tree position, let time pass, change the viewport. Everything else in
//! this crate (the generated fixtures, the test, the comparison through rust/parity/compare.ts) is
//! written against these functions.
//!
//! What `tarve` must provide, in `tarve::testing`:
//!
//! ```ignore
//! pub struct Headless;
//! impl Headless {
//!     /// Runs `view` once (as a component body: its signals live as long as the Headless) in a fresh
//!     /// render scope with no window, compiles it and commits it (onMount runs, refs are set).
//!     pub fn new<V: View + 'static>(view: impl FnOnce() -> V + 'static, viewport: Option<(f64, f64)>) -> Self;
//!     /// The SceneDocument of the last render, as @tarve/core writes it:
//!     /// `{ version, renderer, window, root: { id, kind, style, children, … } }`.
//!     pub fn document(&mut self) -> serde_json::Value;
//!     /// Calls the handler named as @tarve/core's compiled `Handlers` name it (`onClick`,
//!     /// `onCheckedChange`, `onChange`…) of the node at `position` (child indices from the root
//!     /// in `document()`), with `args` decoded from JSON into its parameters; then runs the
//!     /// effects it queued and renders again.
//!     pub fn fire(&mut self, position: &[usize], handler: &str, args: &[serde_json::Value]) -> Result<(), String>;
//!     /// Moves the runtime's clock on by `by`: due timers, effects and motion run, then it renders.
//!     pub fn advance(&mut self, by: std::time::Duration);
//!     /// The viewport breakpoints (`sm`…`2xl`) see changes; it renders again.
//!     pub fn resize(&mut self, width: f64, height: f64);
//! }
//! ```
//!
//! The reactive check (tests/reactive.rs) also sets a signal the view reads and sends what changed
//! (`flush`), and, behind the `absent` feature, binds a prop to absent (`maybe`): `tarve::Prop`
//! must have `Prop::maybe(read: impl Fn() -> Option<T> + 'static) -> Prop<T>`, the prop left out
//! while `read` gives `None`, as TSX's `prop={cond ? value : undefined}`.

use serde_json::Value;

/// A fixture rendered without a window.
pub struct Headless(tarve::testing::Headless);

/// Renders `view` headless; `viewport` is the size breakpoints see (the Window's size when `None`).
pub fn mount<V: tarve::View + 'static>(view: fn() -> V, viewport: Option<(f64, f64)>) -> Headless {
    Headless(tarve::testing::Headless::new(view, viewport))
}

/// `mount` for a view that captures what it needs (a case and its phase signal).
pub fn mount_with<V: tarve::View + 'static>(
    view: impl FnOnce() -> V + 'static,
    viewport: Option<(f64, f64)>,
) -> Headless {
    Headless(tarve::testing::Headless::new(view, viewport))
}

/// A prop left out while `read` gives `None` (`stand_in`: what a plain read gives then).
#[cfg(feature = "absent")]
pub fn maybe<T: Clone + 'static>(
    read: impl Fn() -> Option<T> + 'static,
    stand_in: T,
) -> tarve::Prop<T> {
    tarve::Prop::maybe_or(read, stand_in)
}

impl Headless {
    /// Sends what changed since the last render (a signal set outside a handler). `Headless` has no
    /// commit of its own: a zero-length `advance` runs no timer and commits; the check flushes every
    /// view it compares the same way, so the frame it also shows is shown on both sides.
    pub fn flush(&mut self) {
        self.0.advance(std::time::Duration::ZERO);
    }

    pub fn document(&mut self) -> Value {
        self.0.document()
    }

    /// What the `<canvas>` `id` draws (its last `Command::CanvasDraw`), which `document` leaves out.
    pub fn canvas_drawing(&mut self, id: &str) -> Option<tarve::host::CanvasDrawing> {
        self.0.canvas_drawing(id)
    }

    pub fn fire(
        &mut self,
        position: &[usize],
        handler: &str,
        args: &[Value],
    ) -> Result<(), String> {
        self.0.fire(position, handler, args)
    }

    pub fn advance(&mut self, milliseconds: u64) {
        self.0
            .advance(std::time::Duration::from_millis(milliseconds));
    }

    pub fn resize(&mut self, width: f64, height: f64) {
        self.0.resize(width, height);
    }

    /// Every command sent since the last call (build.rs: when `tarve::testing` provides them).
    #[cfg(tarve_commands)]
    pub fn commands(&mut self) -> Vec<tarve::host::Command> {
        self.0.commands()
    }
}
