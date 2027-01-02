// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks

//! User code whose path looks like that of Kani's instrumentation models: this crate's name ends
//! in `kani` and it has modules `mem_init` and `valid_value`, and a module `proofs_kani` has one
//! too. The valid-value checks leave Kani's models out, but this code is the program's and must be
//! checked. Miri reports each harness without `ok` in its name as undefined behavior.

/// Its functions are `lookalike_kani::mem_init::*`.
mod mem_init {
    pub fn to_bool(b: u8) -> bool {
        unsafe { std::mem::transmute::<u8, bool>(b) }
    }
}

mod valid_value {
    #[derive(Clone, Copy)]
    #[repr(u8)]
    pub enum Flag {
        Off = 0,
        On = 1,
    }
}

mod proofs_kani {
    pub mod mem_init {
        pub fn to_bool(b: u8) -> bool {
            unsafe { std::mem::transmute::<u8, bool>(b) }
        }
    }
}

mod helpers {
    pub fn to_bool(b: u8) -> bool {
        unsafe { std::mem::transmute::<u8, bool>(b) }
    }
}

#[kani::proof]
fn crate_mem_init_invalid_bool() {
    std::hint::black_box(mem_init::to_bool(3));
}

#[kani::proof]
fn module_mem_init_invalid_bool() {
    std::hint::black_box(proofs_kani::mem_init::to_bool(3));
}

/// `ptr::read::<lookalike_kani::valid_value::Flag>`: a function of the standard library,
/// instantiated with a type of the module `valid_value`, reads an invalid `Flag`.
#[kani::proof]
fn std_read_of_module_type() {
    let byte = 3u8;
    let flag = unsafe { std::ptr::read(&byte as *const u8 as *const valid_value::Flag) };
    std::hint::black_box(flag);
}

/// Control: the same transmute in a module with another name.
#[kani::proof]
fn helpers_invalid_bool() {
    std::hint::black_box(helpers::to_bool(3));
}

/// The same code with valid values.
#[kani::proof]
fn valid_ok() {
    std::hint::black_box(mem_init::to_bool(1));
    std::hint::black_box(proofs_kani::mem_init::to_bool(0));
    let byte = 1u8;
    let flag = unsafe { std::ptr::read(&byte as *const u8 as *const valid_value::Flag) };
    std::hint::black_box(flag);
}
