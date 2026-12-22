// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! A clause that drops a trait object. The drop calls the destructor of the vtable, which the
//! clause code must include: here it writes the caller's memory.

struct Noisy(*mut u8);

impl Drop for Noisy {
    fn drop(&mut self) {
        unsafe { *self.0 = 7 };
    }
}

trait Marker {}

impl Marker for Noisy {}

#[kani::requires({ let b: Box<dyn Marker> = Box::new(Noisy(p)); drop(b); true })]
unsafe fn read(p: *mut u8) -> u8 {
    unsafe { *p }
}

#[kani::proof_for_contract(read)]
fn check_read() {
    let mut x: u8 = 1;
    let _ = unsafe { read(&raw mut x) };
}
