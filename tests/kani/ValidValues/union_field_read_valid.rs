// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zvalid-value-checks
//! Regression tests for issue #5381: valid reads and writes of union fields (including
//! `ManuallyDrop` fields) must pass `-Z valid-value-checks`.

use std::mem::ManuallyDrop;
use std::num::NonZeroU8;

union BoolUnion {
    a: u8,
    b: bool,
}

union CharUnion {
    a: u32,
    c: char,
}

union ManDropUnion {
    a: u8,
    b: ManuallyDrop<bool>,
}

union NonZeroUnion {
    a: u8,
    nz: ManuallyDrop<NonZeroU8>,
}

#[kani::proof]
fn valid_union_field_reads_and_writes() {
    let mut u = BoolUnion { a: 0 };
    u.a = std::hint::black_box(2u8);
    assert_eq!(unsafe { u.a }, 2);

    u.b = true;
    assert!(unsafe { u.b });
    assert_eq!(unsafe { u.a }, 1);

    let uc = CharUnion { c: 'A' };
    assert_eq!(unsafe { uc.c }, 'A');

    let mut umd = ManDropUnion { a: 0 };
    umd.a = 3;
    unsafe {
        *umd.b = true;
    }
    assert!(unsafe { *umd.b });
    umd.a = 1;
    assert!(unsafe { *umd.b });

    let mut unz = NonZeroUnion { a: 5 };
    assert_eq!(unsafe { unz.nz.get() }, 5);
    unsafe {
        unz.nz = ManuallyDrop::new(NonZeroU8::new(7).unwrap());
    }
    assert_eq!(unsafe { unz.nz.get() }, 7);
}
