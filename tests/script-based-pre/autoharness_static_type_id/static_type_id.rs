// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The reproducer of https://github.com/model-checking/kani/issues/5430.

use std::any::TypeId;
static ID_ISIZE: TypeId = TypeId::of::<isize>();
fn main() {
    assert_eq!(ID_ISIZE, TypeId::of::<isize>())
}
