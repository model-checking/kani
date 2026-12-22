// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! The value that `old` saves does not exist in the program, so its destructor is not part of its
//! behavior: Kani does not run it. Here the destructor writes a global, which keeps its value
//! when the program runs, also in the caller of the replacement.

static mut DROPS: u32 = 0;

struct Token(u32);

impl Clone for Token {
    fn clone(&self) -> Self {
        Token(self.0)
    }
}

impl Drop for Token {
    fn drop(&mut self) {
        unsafe { DROPS = DROPS.wrapping_add(1) };
    }
}

#[kani::ensures(|_r: &()| old(*t).0 == t.0)]
fn take(t: &Token) {}

#[kani::proof_for_contract(take)]
fn take_check() {
    let t = Token(kani::any());
    unsafe { DROPS = 0 };
    take(&t);
    assert!(unsafe { DROPS } == 0, "`take` drops no Token when the program runs");
    core::mem::forget(t);
}

#[kani::proof]
#[kani::stub_verified(take)]
fn take_replace() {
    let t = Token(3);
    unsafe { DROPS = 0 };
    take(&t);
    assert!(unsafe { DROPS } == 0, "`take` drops no Token when the program runs");
    core::mem::forget(t);
}
