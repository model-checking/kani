// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Check constants of single-field structs that `repr(align)` pads: only the bytes of the field
//! hold its value. Kani used to crash on them, see
//! <https://github.com/model-checking/kani/issues/5025>.

use std::hint::black_box;

#[repr(align(8))]
#[derive(Clone, Copy)]
struct Aligned<T>(T);

#[repr(align(32))]
#[derive(Clone, Copy)]
struct Outer(Aligned<u32>);

const UINT: Aligned<u32> = Aligned(5);
const INT: Aligned<i8> = Aligned(-3);
const BOOL: Aligned<bool> = Aligned(true);
const CHAR: Aligned<char> = Aligned('k');
const FLOAT: Aligned<f32> = Aligned(1.5);
const NESTED: Outer = Outer(Aligned(7));

#[kani::proof]
fn check_padded_scalars() {
    assert_eq!(black_box(UINT).0, 5);
    assert_eq!(black_box(INT).0, -3);
    assert!(black_box(BOOL).0);
    assert_eq!(black_box(CHAR).0, 'k');
    assert_eq!(black_box(FLOAT).0, 1.5);
    assert_eq!(black_box(NESTED).0.0, 7);
}

#[repr(align(16))]
#[derive(Clone, Copy)]
struct AlignedRef(&'static u16);

const REF: AlignedRef = AlignedRef(&300);

#[kani::proof]
fn check_padded_reference() {
    assert_eq!(*black_box(REF).0, 300);
}

/// The padding bytes are initialized here, and still not part of the value.
const INIT_PADDING: Aligned<bool> =
    unsafe { std::mem::transmute::<[u8; 8], Aligned<bool>>([1, 9, 9, 9, 9, 9, 9, 9]) };

#[kani::proof]
fn check_initialized_padding() {
    assert!(black_box(INIT_PADDING).0);
}
