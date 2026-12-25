// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts
//! Test function contracts on generic trait implementations based on SliceIndex.
//! Regression test for https://github.com/model-checking/kani/issues/1997
//! and https://github.com/model-checking/kani/issues/4084.

trait SliceIndex<T: ?Sized> {
    type Output: ?Sized;
    unsafe fn get_unchecked(self, slice: *const T) -> *const Self::Output;
}

impl<T> SliceIndex<[T]> for usize {
    type Output = T;

    #[kani::requires(!slice.is_null())]
    #[kani::requires(self < slice.len())]
    unsafe fn get_unchecked(self, slice: *const [T]) -> *const Self::Output {
        unsafe { (*slice).as_ptr().add(self) }
    }
}

#[kani::proof_for_contract(<usize as SliceIndex<[i32]>>::get_unchecked)]
fn test_generic_slice_contract() {
    let data = [1i32, 2, 3, 4, 5];
    let slice_ptr = &data as *const [i32];

    // An arbitrary index: the check assumes the precondition, so it only checks the indices in
    // bounds. A harness whose index always violates the precondition (as this one used to) checks
    // nothing, and Kani fails it as vacuous.
    let index: usize = kani::any();
    unsafe {
        let _ptr = index.get_unchecked(slice_ptr);
    }
}
