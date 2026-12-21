// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! A contract replacement must not run the destructor of an argument that the function
//! consumes: the contract describes what happens to it. Kani used to move every argument into
//! a binding of the replacement, which dropped it after the postcondition was assumed, so the
//! caller saw the effects of a destructor that the function never runs. Here `Token` sets
//! `FLAG` to `false` when it is dropped, and every function consumes its `Token` and sets
//! `FLAG` to `true`.
//!
//! An argument that the function does not consume is still dropped by the replacement, after
//! the postcondition is assumed, as the function drops it when it returns.

static mut FLAG: bool = false;

struct Token;

impl Drop for Token {
    fn drop(&mut self) {
        unsafe {
            FLAG = false;
        }
    }
}

impl Token {
    /// Consumes the receiver.
    #[kani::modifies(&raw mut FLAG)]
    #[kani::ensures(|_| unsafe { FLAG })]
    fn finish(self) {
        core::mem::forget(self);
        unsafe {
            FLAG = true;
        }
    }

    /// Does not consume the receiver: it is dropped when the method returns.
    #[kani::ensures(|&r| r == 1)]
    fn peek(self) -> u8 {
        1
    }
}

#[kani::modifies(&raw mut FLAG)]
#[kani::ensures(|_| unsafe { FLAG })]
fn consume(t: Token) {
    core::mem::forget(t);
    unsafe {
        FLAG = true;
    }
}

/// Does not consume `t`: it is dropped when the function returns.
#[kani::ensures(|&r| r == 1)]
fn borrow(t: Token) -> u8 {
    let _ = &t;
    1
}

#[kani::proof_for_contract(consume)]
fn check_consume() {
    consume(Token);
}

#[kani::proof_for_contract(Token::finish)]
fn check_finish() {
    Token.finish();
}

#[kani::proof_for_contract(borrow)]
fn check_borrow() {
    borrow(Token);
}

#[kani::proof_for_contract(Token::peek)]
fn check_peek() {
    Token.peek();
}

/// `consume` sets `FLAG`, so this assertion must fail.
#[kani::proof]
#[kani::stub_verified(consume)]
fn stub_consume() {
    consume(Token);
    assert!(!unsafe { FLAG }, "consume clears FLAG");
}

/// `finish` sets `FLAG`, so this assertion must fail.
#[kani::proof]
#[kani::stub_verified(Token::finish)]
fn stub_finish() {
    Token.finish();
    assert!(!unsafe { FLAG }, "finish clears FLAG");
}

/// `borrow` and `peek` drop their `Token`, which clears `FLAG`.
#[kani::proof]
#[kani::stub_verified(borrow)]
#[kani::stub_verified(Token::peek)]
fn stub_borrow_and_peek() {
    unsafe {
        FLAG = true;
    }
    borrow(Token);
    assert!(!unsafe { FLAG }, "borrow drops its token");
    unsafe {
        FLAG = true;
    }
    Token.peek();
    assert!(!unsafe { FLAG }, "peek drops its token");
}

/// The replacement does not free the box that `pass_through` consumes, which is not a failure.
#[kani::ensures(|r: &Box<u8>| **r == old(*b))]
fn pass_through(b: Box<u8>) -> Box<u8> {
    b
}

#[kani::proof_for_contract(pass_through)]
fn check_pass_through() {
    let _ = pass_through(Box::new(kani::any()));
}

#[kani::proof]
#[kani::stub_verified(pass_through)]
fn stub_pass_through() {
    let r = pass_through(Box::new(3));
    assert!(*r == 3);
}

/// The recursive call `rec(false, t)` consumes `t` and sets `FLAG`, so `rec(true, _)` returns
/// `true` and the postcondition is false.
#[kani::modifies(&raw mut FLAG)]
#[kani::ensures(|&r| !outer || !r)]
fn rec(outer: bool, t: Token) -> bool {
    if outer {
        rec(false, t);
        unsafe { FLAG }
    } else {
        core::mem::forget(t);
        unsafe {
            FLAG = true;
        }
        false
    }
}

#[kani::proof_for_contract(rec)]
fn check_rec() {
    unsafe {
        FLAG = kani::any();
    }
    rec(kani::any(), Token);
}
