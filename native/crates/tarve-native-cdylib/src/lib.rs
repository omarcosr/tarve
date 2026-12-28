//! tarve_native's C ABI as a shared library: the functions it exports are tarve_native's own
//! `#[no_mangle]` ones, which a cdylib exports from the crates it links.
extern crate native;

#[cfg(tarve_delay_load)]
mod delay_load;
