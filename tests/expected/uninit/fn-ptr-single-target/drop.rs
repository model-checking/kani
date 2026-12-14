// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

#[inline(never)]
fn write_padded(ptr: *mut u128) {
    unsafe { *(ptr as *mut (u8, u32, u64)) = (4, 4, 4) };
}

struct ViaFnPtr(*mut u128);
impl Drop for ViaFnPtr {
    fn drop(&mut self) {
        let f: fn(*mut u128) = write_padded;
        f(self.0);
    }
}

#[kani::proof]
fn fn_ptr_in_drop() {
    let mut value: u128 = 0;
    {
        let _d = ViaFnPtr(&raw mut value);
    }
    let _read = value; // UB: reads a padding byte
}

struct ViaPaddedDrop(*mut u128);
impl Drop for ViaPaddedDrop {
    fn drop(&mut self) {
        let f: fn(*mut u128) = write_padded;
        f(self.0);
    }
}

#[kani::proof]
fn fn_ptr_in_mem_drop() {
    let mut value = 0u128;
    drop(ViaPaddedDrop(&raw mut value));
    let _read = value; // Reads a padding byte.
}
