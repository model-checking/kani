// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z unstable-options --cbmc-args --object-bits 40

//! Verify that `any_slice_ref_unbounded` follows custom `--object-bits` settings rather than
//! assuming the default 16 object bits. With 40 object bits on 64-bit targets, CBMC's allocation
//! limit is `2^(64 - 40 - 1) = 8 MiB`.

const MAX_BYTES_40_BITS: usize = 1usize << (usize::BITS - 40 - 1);

#[kani::proof]
fn check_custom_object_bits_limit() {
    let b = kani::arbitrary::any_slice_ref_unbounded::<u8>();
    assert!(b.len() <= MAX_BYTES_40_BITS);
    kani::cover!(b.len() == MAX_BYTES_40_BITS, "custom object-bits limit reachable");
    assert_eq!(b.as_ptr().wrapping_add(b.len()) == b.as_ptr(), b.is_empty());
    assert_eq!(b.iter().len(), b.len());
}
