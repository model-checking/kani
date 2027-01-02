// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! Static initialization must preserve padding and subsequent writes (#5457).

#[repr(C)]
struct Padded(u8, u32);

struct Pointer(*const u8);
unsafe impl Sync for Pointer {}

static DATA: [Padded; 16] = [const { Padded(1, 2) }; 16];
static PTR: Pointer = Pointer(&DATA[15].0);

#[kani::proof]
fn read_static_padding_through_pointer() {
    unsafe {
        let _padding = *PTR.0.add(1);
    }
}

static mut BYTE: u8 = 17;
static ALIAS: Pointer = Pointer(&raw const BYTE);

#[kani::proof]
fn read_after_deinitialization() {
    use std::mem::MaybeUninit;
    unsafe {
        ALIAS.0.cast_mut().cast::<MaybeUninit<u8>>().write(MaybeUninit::uninit());
        // Taking the address again must not restore the initial value's shadow state.
        let _byte = *(&raw const BYTE);
    }
}
