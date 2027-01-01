// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! A function contract clause that moves `self` (or another captured variable) suppresses its
//! destructor when the contract runs as a replacement. Because contract closures are `FnOnce`,
//! Kani type-checks each clause expression in a dead `FnMut` closure so the borrow checker rejects
//! moves out of captured variables while allowing borrows and `&mut` reborrows.

static mut DROPPED: bool = false;

struct Token(u8);

impl Drop for Token {
    fn drop(&mut self) {
        unsafe { DROPPED = true };
    }
}

impl Token {
    fn into_raw(self) -> u8 {
        let raw = self.0;
        std::mem::forget(self);
        raw
    }

    fn into_raw_ptr(self) -> *const u8 {
        let ptr = &self.0 as *const u8;
        std::mem::forget(self);
        ptr
    }

    #[kani::requires(self.into_raw() != 0)]
    fn move_in_requires(self) {}

    #[kani::panics_if(self.into_raw() != 0)]
    fn move_in_panics_if(self) -> u8 {
        self.0
    }

    #[kani::panics_only_if(self.into_raw() != 0)]
    fn move_in_panics_only_if(self) -> u8 {
        self.0
    }

    #[kani::ensures(|r: &u8| old(self.into_raw()) == *r)]
    fn move_in_old(self) -> u8 {
        self.into_raw()
    }

    #[kani::modifies(self.into_raw_ptr())]
    fn move_in_modifies(self) {}

    // Reading fields or borrowing `&mut self` without moving `self` remains accepted.
    #[kani::requires(self.0 != 0)]
    #[kani::ensures(|r: &u8| old(self.0) == *r)]
    fn read_receiver_ok(self) -> u8 {
        self.0
    }

    #[kani::requires(self.bump_mut() != 0)]
    fn mut_borrow_receiver_ok(&mut self) -> &mut u8 {
        &mut self.0
    }

    fn bump_mut(&mut self) -> u8 {
        self.0
    }
}

#[kani::proof]
fn harness() {
    Token(1).read_receiver_ok();
    let mut t = Token(1);
    t.mut_borrow_receiver_ok();
}
