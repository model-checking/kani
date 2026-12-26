// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Checks that a pointer to a function's argument is dangling once the function returns, and that
//! a pointer to a field of a local is dangling once the local's scope ends, as a pointer to the
//! whole local already is.

/// Returns a pointer to its own argument.
#[inline(never)]
fn addr_of_arg(x: u32) -> *const u32 {
    &raw const x
}

/// Returns a pointer to a field of its own argument.
#[inline(never)]
fn addr_of_arg_field(pair: (u32, u32)) -> *const u32 {
    &raw const pair.1
}

/// Reads its argument through a pointer while the argument is alive.
#[inline(never)]
fn read_arg_through_pointer(x: u32) -> u32 {
    let p = &raw const x;
    unsafe { *p }
}

#[kani::proof]
fn arg_read_after_return() {
    let p = addr_of_arg(7);
    let _v = unsafe { *p };
}

#[kani::proof]
fn arg_field_read_after_return() {
    let p = addr_of_arg_field((1, 2));
    let _v = unsafe { *p };
}

#[kani::proof]
fn local_field_read_after_scope() {
    let p: *const u32;
    {
        let pair = (1u32, 2u32);
        p = &raw const pair.1;
    }
    let _v = unsafe { *p };
}

#[kani::proof]
fn arg_read_before_return() {
    assert_eq!(read_arg_through_pointer(7), 7);
}
