// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! A call to an intrinsic that runs its fallback body (`select_unpredictable`) passes the state
//! of unions in its arguments and return value like any other call: the selected value keeps
//! its state, and later calls do not find a stale entry in the argument buffer.

#![feature(core_intrinsics)]
#![allow(internal_features)]

use std::intrinsics::select_unpredictable;
use std::mem::MaybeUninit;

#[inline(never)]
fn make_pair() -> MaybeUninit<[u64; 2]> {
    MaybeUninit::new([3, 4])
}

/// `hint::select_unpredictable` selects through the intrinsic on `MaybeUninit<T>` values.
#[kani::proof]
fn hint_select_pointer_ok() {
    let (left, right) = (17u64, 43u64);
    let condition: bool = kani::any();
    let picked =
        std::hint::select_unpredictable(condition, &left as *const u64, &right as *const u64);
    assert_eq!(unsafe { *picked }, if condition { 17 } else { 43 });
}

#[kani::proof]
fn select_initialized_ok() {
    let condition: bool = kani::any();
    let picked = select_unpredictable(condition, MaybeUninit::new(1u32), MaybeUninit::new(2u32));
    assert_eq!(unsafe { picked.assume_init() }, if condition { 1 } else { 2 });
}

/// The uninitialized value is selected when `condition` is false.
#[kani::proof]
fn select_uninitialized_ub() {
    let condition: bool = kani::any();
    let picked = select_unpredictable(condition, MaybeUninit::new(1u32), MaybeUninit::uninit());
    let _ = unsafe { picked.assume_init() };
}

/// A call that returns a union of another size, after the selection.
#[kani::proof]
fn select_then_other_union_return_ok() {
    let condition: bool = kani::any();
    let picked = select_unpredictable(condition, MaybeUninit::new(1u32), MaybeUninit::new(2u32));
    let pair = make_pair();
    assert_eq!(unsafe { pair.assume_init() }, [3, 4]);
    assert_eq!(unsafe { picked.assume_init() }, if condition { 1 } else { 2 });
}
