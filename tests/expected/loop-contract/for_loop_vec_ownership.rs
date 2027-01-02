// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Check that a `for` loop with a loop invariant over a `Vec` keeps the vector allocated during the
//! loop, and frees it afterwards. The loop body owns each item.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

#[kani::proof]
#[kani::unwind(3)]
fn items_are_valid_in_loop() {
    let v = vec![Box::new(1), Box::new(2)];
    #[kani::loop_invariant(true)]
    for x in v {
        assert!(*x == 1 || *x == 2);
    }
}

#[kani::proof]
#[kani::unwind(3)]
fn drop_item_then_read() {
    let v = vec![Box::new(1u8)];
    let p = &*v[0] as *const u8;
    #[kani::loop_invariant(true)]
    for x in v {
        drop(x);
        // The item was moved into `x`, so this memory is freed.
        let _ = unsafe { p.read() };
    }
}

#[kani::proof]
#[kani::unwind(3)]
fn use_after_loop() {
    let v = vec![1u8, 2];
    let p = v.as_ptr();
    #[kani::loop_invariant(true)]
    for _ in v {}
    // The loop consumed the vector.
    let _ = unsafe { p.read() };
}
