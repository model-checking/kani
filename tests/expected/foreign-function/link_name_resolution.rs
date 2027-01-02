// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Foreign declarations with `#[link_name]` must resolve by their linked symbol
//! name, not fall back to an unrelated symbol matching their Rust identifier
//! (e.g. a `#[no_mangle]` function, a CBMC built-in, or a Rust allocator shim).
//! <https://github.com/model-checking/kani/issues/5464>

#[unsafe(no_mangle)]
pub extern "C" fn foo(x: u32) -> u32 {
    x
}

#[unsafe(no_mangle)]
pub extern "C" fn real_foo(x: u32) -> u32 {
    x + 1
}

mod decl {
    unsafe extern "C" {
        #[link_name = "real_foo"]
        pub fn foo(x: u32) -> u32;
    }
}

mod builtin_clash {
    unsafe extern "C" {
        #[link_name = "real_fabs"]
        pub fn fabs(x: f64) -> f64;
    }
}

mod direct_builtin {
    unsafe extern "C" {
        pub fn fabs(x: f64) -> f64;
    }
}

mod alloc_clash {
    unsafe extern "C" {
        #[link_name = "real_custom_alloc"]
        pub fn __rust_alloc(size: usize, align: usize) -> *mut u8;
    }
}

mod explicit_link {
    unsafe extern "C" {
        #[link_name = "foo"]
        pub fn alias_foo(x: u32) -> u32;

        #[link_name = "fabs"]
        pub fn alias_fabs(x: f64) -> f64;
    }
}

#[kani::proof]
fn link_name_clash_with_no_mangle_fails() {
    assert!(foo(1) == 1);
    assert!(unsafe { decl::foo(1) } == 1);
}

#[kani::proof]
fn link_name_clash_with_builtin_fails() {
    assert!(unsafe { builtin_clash::fabs(-1.0) } == 1.0);
}

#[kani::proof]
fn link_name_clash_with_alloc_shim_fails() {
    let _p = unsafe { alloc_clash::__rust_alloc(4, 4) };
}

#[kani::proof]
fn direct_link_name_and_alloc_still_resolve() {
    assert!(foo(1) == 1);
    assert!(unsafe { explicit_link::alias_foo(1) } == 1);
    assert!(unsafe { direct_builtin::fabs(-1.0) } == 1.0);
    assert!(unsafe { explicit_link::alias_fabs(-1.0) } == 1.0);
    let v = vec![1u8, 2, 3];
    assert_eq!(v.len(), 3);
}
