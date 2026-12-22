// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! A directly tagged enum whose largest variant ends before the enum's size must get trailing
//! padding, so that its goto type has the size rustc gives it. Kani used to pad only up to the
//! end of the largest variant, so an array of these enums put element 1 at the wrong offset:
//! reads through a pointer at `size_of::<E>()` missed the element, true assertions failed and
//! a false one verified. See https://github.com/model-checking/kani/issues/5077.

#[derive(Clone, Copy)]
#[repr(C)]
#[allow(dead_code)]
enum ReprC {
    V0(u8),
    V1,
}

#[derive(Clone, Copy)]
#[repr(u32)]
enum ReprU32 {
    A(u8),
    B(u8, u8),
}

#[derive(Clone, Copy)]
#[repr(C, u8)]
enum ReprCU8 {
    A(u16),
    B([u8; 3]),
}

#[kani::proof]
fn repr_c_array_element() {
    assert_eq!(std::mem::size_of::<ReprC>(), 8);
    let a = [ReprC::V1, ReprC::V0(9)];
    let second = unsafe { *a.as_ptr().add(1) };
    assert!(matches!(second, ReprC::V0(9)));
}

#[kani::proof]
#[kani::should_panic]
fn repr_c_false_claim() {
    let a = [ReprC::V1, ReprC::V1, ReprC::V1, ReprC::V0(0), ReprC::V0(1)];
    let third = unsafe { *a.as_ptr().add(2) };
    // `a[2]` is `V1`, so this assertion fails.
    assert!(!matches!(third, ReprC::V1));
}

#[kani::proof]
fn repr_c_maybe_uninit() {
    let m = std::mem::MaybeUninit::new(ReprC::V0(3));
    let e = unsafe { m.assume_init() };
    assert!(matches!(e, ReprC::V0(3)));
}

#[kani::proof]
fn repr_u32_bytes() {
    assert_eq!(std::mem::size_of::<ReprU32>(), 8);
    let arr = [ReprU32::A(1), ReprU32::B(7, 8)];
    let p = arr.as_ptr() as *const u8;
    // The tag of element 1, then its second field.
    assert_eq!(unsafe { *p.add(8) }, 1);
    assert_eq!(unsafe { *p.add(8 + 5) }, 8);
    let copy = arr;
    assert!(matches!(copy[1], ReprU32::B(7, 8)));
}

#[kani::proof]
fn repr_c_u8_bytes() {
    assert_eq!(std::mem::size_of::<ReprCU8>(), 6);
    let arr = [ReprCU8::A(1), ReprCU8::B([7, 8, 9])];
    let p = arr.as_ptr() as *const u8;
    // The tag of element 1, then the last byte of its array.
    assert_eq!(unsafe { *p.add(6) }, 1);
    assert_eq!(unsafe { *p.add(6 + 4) }, 9);
    let copy = arr;
    assert!(matches!(copy[1], ReprCU8::B([7, 8, 9])));
}
