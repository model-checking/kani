// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks
//! Check that a pointer cast of a wide pointer whose vtable word was overwritten through a
//! `*mut usize` reports the invalid pointer, whatever type it is cast to.

trait A {
    fn f(&self) -> u8 {
        0
    }
}
impl A for u8 {}

macro_rules! forged_cast {
    ($name:ident, $ty:ty) => {
        #[kani::proof]
        fn $name() {
            let mut x: u8 = 1;
            let mut p: *mut dyn A = &mut x as *mut u8 as *mut dyn A;
            unsafe { *(&mut p as *mut *mut dyn A as *mut usize).add(1) = 0x1234 };
            let q = p as $ty;
            std::hint::black_box(q);
        }
    };
}
forged_cast!(cast_to_const_bool_should_fail, *const bool);
forged_cast!(cast_to_mut_unit_should_fail, *mut ());
forged_cast!(cast_to_mut_u8_should_fail, *mut u8);
forged_cast!(cast_to_mut_bool_should_fail, *mut bool);

#[kani::proof]
fn cast_valid() {
    let mut x: u8 = 1;
    let p: *mut dyn A = &mut x as *mut u8 as *mut dyn A;
    let q = p as *mut u8;
    assert!(unsafe { *q } == 1);
}
