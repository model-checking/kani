// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! Checks that the points-to analysis follows calls into a constructor defined in another crate
//! and used as a function value, whose body `rustc_public::Instance::body()` does not return
//! (https://github.com/model-checking/kani/issues/4852). In each harness, the pointer reaches the
//! write only through the `Some` constructor, so the padding read is caught only if the analysis
//! uses the constructor's body.

/// Delayed UB via a pointer passed through the `Some` constructor.
#[kani::proof]
fn delayed_ub_through_ctor() {
    unsafe {
        let mut value: u128 = 0;
        let ptr = Some(&mut value as *mut u128).map(Some).unwrap().unwrap();
        let ptr = ptr as *mut (u8, u32, u64);
        *ptr = (4, 4, 4);
        let c: u128 = value; // UB: This reads a padding value!
    }
}

/// Same as above, but the constructor is called a second time with a pointer to another value
/// first. Both calls share the constructor's body, and each must still connect its own argument.
#[kani::proof]
fn delayed_ub_through_ctor_second_call() {
    unsafe {
        let mut other: u128 = 0;
        let mut value: u128 = 0;
        let other_ptr = Some(&mut other as *mut u128).map(Some).unwrap().unwrap();
        let ptr = Some(&mut value as *mut u128).map(Some).unwrap().unwrap();
        *other_ptr = 1;
        let ptr = ptr as *mut (u8, u32, u64);
        *ptr = (4, 4, 4);
        let c: u128 = value; // UB: This reads a padding value!
    }
}
