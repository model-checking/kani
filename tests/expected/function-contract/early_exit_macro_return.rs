// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! A `return` that a macro expansion puts in a precondition cannot be seen by the contract
//! macros, but it only leaves the closure in which Kani evaluates the precondition. So the
//! precondition of `f` is false where `c` is `None`: its proof assumes it, and its replacement
//! checks it and reports the call `f(None)` of `caller`.

macro_rules! is_true {
    ($e:expr) => {
        match $e {
            Some(b) => b,
            None => return false,
        }
    };
}

#[kani::requires(is_true!(c))]
fn f(c: Option<bool>) -> bool {
    c.unwrap()
}

#[kani::proof_for_contract(f)]
fn check_f() {
    let _ = f(kani::any());
}

#[kani::proof]
#[kani::stub_verified(f)]
fn caller() {
    let _ = f(None);
}
