// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
//! Checks that concrete playback stops with a clear panic, instead of hanging, when a harness
//! calls a memory predicate that only Kani can evaluate.
//! Regression test for <https://github.com/model-checking/kani/issues/5280>.

#[kani::proof]
fn can_dereference_caller() {
    let x: u32 = kani::any();
    assert!(kani::mem::can_dereference(&x as *const u32));
    assert!(x != 7);
}

#[kani::proof]
fn same_allocation_caller() {
    let x: u32 = kani::any();
    let ptr = &x as *const u32;
    assert!(kani::mem::same_allocation(ptr, ptr));
    assert!(x != 7);
}
