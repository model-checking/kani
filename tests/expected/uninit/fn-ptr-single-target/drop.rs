// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

#[inline(never)]
fn write<T, U: Copy>(ptr: *mut T, value: U) {
    unsafe { *(ptr as *mut U) = value };
}

macro_rules! via_drop {
    ($ty:ident, $pointee:ty, $invoke:ident, $value:expr) => {
        #[inline(never)]
        fn $invoke(ptr: *mut $pointee) {
            let f: fn(*mut $pointee, _) = write;
            f(ptr, $value);
        }
        struct $ty(*mut $pointee);
        impl Drop for $ty {
            fn drop(&mut self) {
                $invoke(self.0);
            }
        }
    };
}
via_drop!(ViaPaddedDrop, u128, invoke_padded, (4u8, 4u32, 4u64));
via_drop!(ViaByteDrop, u8, invoke_byte, 1u8);

#[kani::proof]
fn fn_ptr_in_drop() {
    let mut value = 0u128;
    drop(ViaPaddedDrop(&raw mut value));
    let _read = value; // Reads a padding byte.
}

#[kani::proof]
fn scope_end_with_byte_write() {
    let mut value = 0u8;
    let _d = ViaByteDrop(&raw mut value);
}
