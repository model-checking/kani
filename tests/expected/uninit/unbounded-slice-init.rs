// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// kani-flags: -Z uninit-checks

//! Verify that unbounded slice and `Vec` models produce memory marked initialized under
//! `-Z uninit-checks` while preserving nondeterministic element values.

#[kani::proof]
fn check_slice_ref_u8() {
    let b = kani::arbitrary::any_slice_ref_unbounded::<u8>();
    kani::cover!(b.is_empty(), "empty slice");
    kani::cover!(b.len() > 100_000, "large slice");
    if !b.is_empty() {
        kani::cover!(b[0] == b'!', "nonzero byte");
        kani::cover!(b[0] == 0, "zero byte");
    }
}

#[kani::proof]
fn check_slice_ref_u32() {
    let s = kani::arbitrary::any_slice_ref_unbounded::<u32>();
    kani::assume(s.len() <= 1024);
    if !s.is_empty() {
        let first = s[0];
        let last = s[s.len() - 1];
        kani::cover!(first == u32::MAX, "max u32");
        kani::cover!(last == 0x1234_5678, "arbitrary last u32");
    }
}

#[kani::proof]
fn check_slice_mut_i32() {
    let s = kani::arbitrary::any_slice_mut_unbounded::<i32>();
    if !s.is_empty() {
        let orig = s[0];
        kani::cover!(orig == i32::MIN, "min i32");
        s[0] = 42;
        assert_eq!(s[0], 42);
    }
}

#[kani::proof]
fn check_vec_u16() {
    let v = kani::arbitrary::any_vec_unbounded::<u16>();
    kani::cover!(v.is_empty(), "empty vec");
    if !v.is_empty() {
        kani::cover!(v[0] == u16::MAX, "max u16");
    }
}

#[kani::proof]
fn check_slice_ref_zst() {
    let s = kani::arbitrary::any_slice_ref_unbounded::<()>();
    if !s.is_empty() {
        let () = s[0];
    }
}
