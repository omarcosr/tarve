//! Prints what the runtime exposes, as rust/parity/coverage.ts reads it (`tarve::surface::describe`).

fn main() {
    println!("{}", tarve::surface::describe());
}
