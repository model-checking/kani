// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Macro hygiene lets a `macro` declare two fields (or variants) with the same name. Kani used to
//! crash with "Components contain duplicates" on such a type:
//! https://github.com/model-checking/kani/issues/5429
//!
//! Check that each field and variant is still a component of its own, in structs, unions, enums,
//! constants and unsizing coercions.

#![feature(decl_macro)]
#![feature(coerce_unsized, unsize)]

use std::marker::Unsize;
use std::ops::CoerceUnsized;

// Inside the macro, `field` and `A` are hygienic: they are different names from the `field` and
// `A` that the caller passes in, so each type has two fields (or variants) named alike.
macro define(
    $field:ident, $variant:ident, $s:ident, $u:ident, $e:ident, $p:ident,
    $new_s:ident, $hyg_s:ident, $c:ident, $new_u:ident, $hyg_u:ident, $hyg_e:ident,
    $new_p:ident, $hyg_p:ident
) {
    #[derive(Clone, Copy, PartialEq, Debug, kani::Arbitrary)]
    pub struct $s {
        field: u8,
        $field: u16,
    }
    pub fn $new_s(a: u8, b: u16) -> $s {
        $s { field: a, $field: b }
    }
    pub fn $hyg_s(s: &$s) -> u8 {
        s.field
    }
    pub const $c: $s = $s { field: 7, $field: 0x0708 };

    pub union $u {
        field: u8,
        $field: u16,
    }
    pub fn $new_u(a: u8) -> $u {
        $u { field: a }
    }
    pub fn $hyg_u(u: &$u) -> u8 {
        unsafe { u.field }
    }

    #[derive(Clone, Copy, PartialEq, Debug)]
    pub enum $e {
        A(u8),
        $variant(u16),
    }
    pub fn $hyg_e(x: u8) -> $e {
        $e::A(x)
    }

    pub struct $p<T: ?Sized> {
        field: u8,
        $field: Box<T>,
    }
    impl<T: ?Sized + Unsize<U>, U: ?Sized> CoerceUnsized<$p<U>> for $p<T> {}
    pub fn $new_p<T>(a: u8, b: Box<T>) -> $p<T> {
        $p { field: a, $field: b }
    }
    pub fn $hyg_p<T: ?Sized>(p: &$p<T>) -> u8 {
        p.field
    }
}

define!(field, A, S, U, E, P, new_s, hyg_s, C, new_u, hyg_u, hyg_e, new_p, hyg_p);

#[kani::proof]
fn check_struct() {
    let a: u8 = kani::any();
    let b: u16 = kani::any();
    let s = new_s(a, b);
    assert_eq!(hyg_s(&s), a);
    assert_eq!(s.field, b);
    assert_eq!(hyg_s(&C), 7);
    assert_eq!(C.field, 0x0708);
    let any: S = kani::any();
    let copy = any;
    assert_eq!(copy, any);
    assert_eq!(hyg_s(&copy), hyg_s(&any));
}

#[kani::proof]
fn check_union() {
    let u = new_u(1);
    assert_eq!(hyg_u(&u), 1);
    let v = U { field: 0x0102 };
    assert_eq!(unsafe { v.field }, 0x0102);
}

#[kani::proof]
fn check_enum() {
    let x: u16 = kani::any();
    let e = E::A(x);
    let h = hyg_e(3);
    assert!(e != h);
    match e {
        E::A(y) => assert_eq!(y, x),
        _ => unreachable!(),
    }
    assert!(!matches!(h, E::A(_)));
}

#[kani::proof]
fn check_coercion() {
    let p: P<[u8; 3]> = new_p(5, Box::new([1, 2, 3]));
    let q: P<[u8]> = p;
    assert_eq!(hyg_p(&q), 5);
    assert_eq!(q.field.len(), 3);
    assert_eq!(q.field[2], 3);
}

/// The field `field` that the caller can name is the second one, so this must fail.
#[kani::proof]
fn check_wrong_field() {
    let s = new_s(1, 2);
    assert_eq!(s.field, 1);
}
