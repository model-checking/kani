// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! A `TypeId` stored in a static used to crash the compiler with "not yet implemented":
//! https://github.com/model-checking/kani/issues/5430
//!
//! The pointer-sized chunks of a `TypeId` carry provenance to a `GlobalAlloc::TypeId` during
//! const evaluation. At run time each chunk is just an integer, and comparing two `TypeId`s
//! compares those integers.

use std::any::TypeId;

static ID_ISIZE: TypeId = TypeId::of::<isize>();
static IDS: [TypeId; 2] = [TypeId::of::<u8>(), TypeId::of::<String>()];

#[kani::proof]
fn check_static_type_id() {
    assert_eq!(ID_ISIZE, TypeId::of::<isize>());
    assert_ne!(ID_ISIZE, TypeId::of::<usize>());
    assert_eq!(IDS[0], TypeId::of::<u8>());
    assert_eq!(IDS[1], TypeId::of::<String>());
    assert_ne!(IDS[0], IDS[1]);
    let by_ref: &'static TypeId = &ID_ISIZE;
    assert_eq!(*by_ref, TypeId::of::<isize>());
}

/// The static holds the id of `isize`, not of `usize`, so this assertion must fail.
#[kani::proof]
fn check_static_type_id_wrong_type() {
    assert_eq!(ID_ISIZE, TypeId::of::<usize>());
}
