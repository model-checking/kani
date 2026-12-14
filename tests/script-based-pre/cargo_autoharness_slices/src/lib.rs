// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// Test that the autoharness subcommand supports slice reference (`&[T]`, `&mut [T]`) and
// string slice (`&str`) arguments. Primitive integer/float slices are generated unbounded via
// `AnySliceRefUnbounded` / `AnySliceMutUnbounded`; other slices and strings are bounded by the
// defaults AUTOHARNESS_SLICE_BOUND (16) and AUTOHARNESS_STR_BOUND (4), backed by
// nondeterministic harness-local storage, c.f. the `AnySliceRef` and `AnyStrRef` models.
// The "TEST NOTE" comments explain the expected result per function.

// TEST NOTE: should FAIL with an unwinding assertion: `&[u32]` is generated unbounded, so the
// default loop bound cannot cover arbitrary slice lengths.
pub fn sum(xs: &[u32]) -> u64 {
    xs.iter().map(|&x| x as u64).sum()
}

// TEST NOTE: should FAIL: the slice may be empty, so the index may be out of bounds.
pub fn first(xs: &[u8]) -> u8 {
    xs[0]
}

// TEST NOTE: should FAIL with an unwinding assertion: `&mut [u8]` is generated unbounded, so
// iterating over all elements exceeds the default loop bound.
pub fn zero_all(xs: &mut [u8]) {
    for x in xs.iter_mut() {
        *x = 0;
    }
}

// TEST NOTE: should PASS, and the cover checks must be SATISFIED: nonempty slices of
// nondeterministic contents and length are generated.
pub fn slice_cover(xs: &[u8]) {
    kani::cover!(xs.len() == 16 && xs[0] == 255, "maximum-length slice with nondet contents");
    kani::cover!(xs.is_empty(), "empty slice");
}

// TEST NOTE: should PASS: iterating over the chars of a nondeterministic string.
pub fn count_a(s: &str) -> usize {
    s.chars().filter(|&c| c == 'a').count()
}

// TEST NOTE: should FAIL: the string may be empty, so the index may be out of bounds.
pub fn first_byte(s: &str) -> u8 {
    s.as_bytes()[0]
}

// TEST NOTE: should PASS, and the cover checks must be SATISFIED: nonempty strings with
// specific contents are generated, including multi-byte (non-ASCII) characters.
pub fn str_cover(s: &str) {
    kani::cover!(s.len() == 3 && s.starts_with('a'), "3-byte string starting with 'a'");
    kani::cover!(s.chars().next() == Some('\u{e9}'), "string starting with a non-ASCII char");
}

// TEST NOTE: should PASS: slices of element types whose Arbitrary implementation the
// compiler derives are supported (the backing array is built element-wise).
pub struct OnlyDerivable {
    pub v: u8,
}

pub fn sum_derivable(xs: &[OnlyDerivable]) -> u64 {
    xs.iter().map(|x| x.v as u64).sum()
}

// TEST NOTE: skipped: nested slice references are not supported (yet).
pub fn nested(xs: &&[u8]) -> usize {
    xs.len()
}
