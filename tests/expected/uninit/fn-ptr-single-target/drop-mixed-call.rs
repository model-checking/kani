// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

use std::{mem::MaybeUninit, ptr::drop_in_place};

#[inline(never)]
fn write_padded(ptr: *mut u128) {
    unsafe { *(ptr as *mut (u8, u32, u64)) = (4, 4, 4) };
}

macro_rules! via_drop {
    ($ty:ident, $invoke:ident) => {
        #[inline(never)]
        fn $invoke(ptr: *mut u128) {
            let f: fn(*mut u128) = write_padded;
            f(ptr);
        }
        struct $ty(*mut u128);
        impl Drop for $ty {
            fn drop(&mut self) {
                $invoke(self.0);
            }
        }
    };
}

via_drop!(ViaDrop, invoke);
via_drop!(ViaVTableDrop, invoke_vtable);
trait Erased {}
impl Erased for ViaVTableDrop {}

#[kani::proof]
fn mixed_call_and_drop() {
    let (mut via_call, mut via_drop) = (0, 0);
    invoke(&raw mut via_call);
    let _d = ViaDrop(&raw mut via_drop);
}

#[kani::proof]
fn mixed_direct_and_vtable_drop() {
    let (mut via_call, mut via_vtable) = (0, 0);
    let mut erased = MaybeUninit::new(ViaVTableDrop(&raw mut via_vtable));
    unsafe {
        drop_in_place(MaybeUninit::new(ViaVTableDrop(&raw mut via_call)).as_mut_ptr());
        drop_in_place(erased.as_mut_ptr() as *mut dyn Erased);
    }
}
