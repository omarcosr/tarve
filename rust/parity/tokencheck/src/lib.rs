//! Checks, without the runtime or any proc macro, that the generated fixture modules
//! (rust/parity/src/fixtures, the matrix's src/matrix and the event check's src/events) and
//! reactive-check modules (rust/parity/src/reactive, src/matrix_reactive) are valid Rust
//! tokens and that their code around `view!` (setup, scenario and case tables) compiles: here
//! `view!` takes any token trees, so rustc's lexer and the parser of every macro invocation see each
//! markup body exactly as the real `view!` will receive it.

// The stub swallows the markup, so what only markup uses looks unused here.
#![allow(dead_code, non_snake_case, unused)]

macro_rules! view {
    ($($tokens:tt)*) => {
        $crate::Stub
    };
}

// The fixtures' `tarve::record!` row types are real structs here, so their field types compile.
extern crate self as tarve;

#[macro_export]
macro_rules! record {
    ($(#[$meta:meta])* $vis:vis struct $name:ident { $($field_vis:vis $field:ident : $type:ty),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq)]
        $vis struct $name { $($field_vis $field: $type),* }
    };
}

pub struct Stub;
pub trait View {
    fn into_node(self) -> Node
    where
        Self: Sized,
    {
        Node
    }
}
impl View for Stub {}
impl View for () {}

pub struct Node;

pub struct Signal<T>(std::marker::PhantomData<T>);
impl<T> Clone for Signal<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Signal<T> {}
impl<T> Signal<T> {
    pub fn get(&self) -> T {
        unimplemented!()
    }
    pub fn set(&self, _: T) {}
    pub fn update(&self, _: impl FnOnce(&mut T)) {}
    pub fn with<R>(&self, _: impl FnOnce(&T) -> R) -> R {
        unimplemented!()
    }
}
pub fn signal<T>(_: T) -> Signal<T> {
    Signal(std::marker::PhantomData)
}

pub struct Headless;
pub fn mount<V: View>(_: fn() -> V, _: Option<(f64, f64)>) -> Headless {
    Headless
}
pub struct Scenario {
    pub name: &'static str,
    pub mount: fn(Option<(f64, f64)>) -> Headless,
}

pub struct Case {
    pub view: fn(usize, Signal<usize>) -> Option<Node>,
    pub index: usize,
    pub fresh: Option<usize>,
    pub absent: bool,
    pub steps: &'static [usize],
    pub name: &'static str,
}

/// The payload types the event check's controlled passes name in their setup.
pub struct DataGridSort;
pub struct ToggleGroupValue;
impl From<&str> for ToggleGroupValue {
    fn from(_: &str) -> Self {
        ToggleGroupValue
    }
}

pub mod prelude {
    pub use super::{
        Case, DataGridSort, Headless, Node, Scenario, Signal, ToggleGroupValue, View, mount, signal,
    };
    pub(crate) use view;
}

#[path = "../../src/fixtures/mod.rs"]
pub mod fixtures;

#[path = "../../src/reactive/mod.rs"]
pub mod reactive;

#[path = "../../src/matrix/mod.rs"]
pub mod matrix;

#[path = "../../src/matrix_reactive/mod.rs"]
pub mod matrix_reactive;

#[path = "../../src/events/mod.rs"]
pub mod events;
