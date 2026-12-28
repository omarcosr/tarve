//! A handler that panics with no `on_error` to hear it: the window closes and the panic ends the
//! process (exit code 101); nothing is left open. tests/window.rs clicks it.
#![allow(non_snake_case)]
use tarve::prelude::*;

fn App() -> impl View {
    view! {
        <Button onClick={|_| panic!("the handler failed")}>"Boom"</Button>
    }
}

fn main() {
    tarve::run(App);
}
