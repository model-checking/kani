// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks
// kani-verify-fail
//! A function that returns a reference whose referent is freed or dead when it returns; the caller
//! ignores the result. Each harness is UB: the returned value is a dangling reference.
//! FIXME: Kani verifies all of them: <https://github.com/model-checking/kani/issues/3759>.

struct FreeOnDrop(*mut u32);

impl Drop for FreeOnDrop {
    fn drop(&mut self) {
        unsafe { drop(Box::from_raw(self.0)) };
    }
}

#[inline(never)]
fn ref_freed_on_return(raw: *mut u32) -> &'static u32 {
    let _guard = FreeOnDrop(raw);
    unsafe { &*raw }
}

#[inline(never)]
fn ref_to_own_local(x: u32) -> &'static u32 {
    let y = x;
    let p: *const u32 = &y;
    unsafe { &*p }
}

#[kani::proof]
fn return_ref_to_freed_box() {
    let raw = Box::into_raw(Box::new(7u32));
    let _r = ref_freed_on_return(raw);
}

#[kani::proof]
fn return_ref_to_dead_local() {
    let _r = ref_to_own_local(7);
}
