// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks
//! Check a trait object at the type its vtable was created for when the vtable comes from a
//! static. The vtables of an empty trait for `u8` and `bool` are equal byte for byte; each must
//! still identify its own type.
#![feature(ptr_metadata)]

use std::ptr;

trait E {}
impl E for u8 {}
impl E for bool {}

static AS_BOOL: &(dyn E + Sync) = &true;
static AS_U8: &(dyn E + Sync) = &1u8;
static TWO: u8 = 2;

/// A `&dyn E` with the data of `TWO` and the metadata of `vtable`.
fn two_with_vtable_of(vtable: &'static (dyn E + Sync)) -> *const (dyn E + Sync) {
    let meta = ptr::metadata(vtable as *const (dyn E + Sync));
    ptr::from_raw_parts(&TWO as *const u8 as *const (), meta)
}

#[kani::proof]
fn static_vtables_are_distinct() {
    let a = ptr::metadata(AS_BOOL as *const (dyn E + Sync));
    let b = ptr::metadata(AS_U8 as *const (dyn E + Sync));
    assert!(a != b);
}

/// 2 is a valid `u8`.
#[kani::proof]
fn two_as_u8_valid() {
    let _keep = ptr::metadata(AS_BOOL as *const (dyn E + Sync));
    let _r: &(dyn E + Sync) = unsafe { &*two_with_vtable_of(AS_U8) };
}

/// 2 is not a valid `bool`.
#[kani::proof]
fn two_as_bool_should_fail() {
    let _keep = ptr::metadata(AS_U8 as *const (dyn E + Sync));
    let _r: &(dyn E + Sync) = unsafe { &*two_with_vtable_of(AS_BOOL) };
}
