// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z uninit-checks

//! Verify that `any_vec_unbounded` only marks the `len` initialized elements as initialized,
//! so reading spare capacity of an empty `Vec` still fails `-Z uninit-checks`.

#[kani::proof]
fn check_unbounded_vec_spare_capacity_is_uninit() {
    let v = kani::arbitrary::any_vec_unbounded::<u8>();
    kani::assume(v.is_empty());
    assert!(v.capacity() >= 1);
    let _byte = unsafe { *v.as_ptr() };
}
