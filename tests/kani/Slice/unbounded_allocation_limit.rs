// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Verify that unbounded slice and `Vec` generators stay within CBMC's allocation limit
//! (`__CPROVER_max_malloc_size`), avoiding false pointer-offset wraparound failures in
//! `slice::iter()`, `as_ptr_range()`, and indexing, while still reaching the full limit.

const DEFAULT_MAX_BYTES: usize = 1usize << (usize::BITS - 16 - 1);

#[kani::proof]
fn check_slice_ref_extent_and_lookup() {
    let b = kani::arbitrary::any_slice_ref_unbounded::<u8>();
    assert!(b.len() <= DEFAULT_MAX_BYTES);
    kani::cover!(b.len() == DEFAULT_MAX_BYTES, "default allocation limit reachable");

    let range = b.as_ptr_range();
    assert_eq!(range.start == range.end, b.is_empty());
    assert_eq!(b.iter().len(), b.len());
    assert_eq!(b.as_ptr().wrapping_add(b.len()) == b.as_ptr(), b.is_empty());

    let idx: usize = kani::any();
    if idx < b.len() {
        assert_eq!(b.get(idx), Some(&b[idx]));
    }
}

#[kani::proof]
fn check_slice_mut_u32_extent() {
    let s = kani::arbitrary::any_slice_mut_unbounded::<u32>();
    let max_elems = DEFAULT_MAX_BYTES / std::mem::size_of::<u32>();
    assert!(s.len() <= max_elems);
    kani::cover!(s.len() == max_elems, "u32 allocation limit reachable");

    let range = s.as_ptr_range();
    assert_eq!(range.start == range.end, s.is_empty());
    assert_eq!(s.iter_mut().len(), s.len());
}

#[kani::proof]
fn check_vec_extent() {
    let v = kani::arbitrary::any_vec_unbounded::<u8>();
    assert!(v.len() <= DEFAULT_MAX_BYTES);
    kani::cover!(v.len() == DEFAULT_MAX_BYTES, "vec allocation limit reachable");

    let range = v.as_ptr_range();
    assert_eq!(range.start == range.end, v.is_empty());
    assert_eq!(v.iter().len(), v.len());
}
