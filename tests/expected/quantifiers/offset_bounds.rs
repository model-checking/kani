// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z quantifiers

// The last offset is past the one-past-the-end pointer, even without a dereference.
#[kani::proof]
fn out_of_bounds_offset() {
    let values = [1u8, 2];
    let p = values.as_ptr();
    assert!(kani::forall!(|i in (0, 4)| unsafe { !p.add(i).is_null() }));
}
