// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zquantifiers

//! Control flow that would leave the code that Kani generates for a clause is rejected in every
//! kind of function contract clause: in the clause itself, in the arguments of a macro or the
//! bounds of a quantifier, and in the argument of `old`, which Kani evaluates before the call,
//! even inside a closure of the postcondition.

#[kani::requires({ if c.is_none() { return None; } true })]
fn requires_return(c: Option<bool>) -> Option<u8> {
    c.map(u8::from)
}

#[kani::requires(matches!(c?, true))]
fn requires_macro_try(c: Option<bool>) -> Option<u8> {
    c.map(u8::from)
}

#[kani::requires(kani::forall!(|i in (0, c? as usize)| i < 2))]
fn requires_quantifier_bound_try(c: Option<bool>) -> Option<u8> {
    c.map(u8::from)
}

#[kani::requires(async { true }.await)]
fn requires_await(c: Option<bool>) -> Option<u8> {
    c.map(u8::from)
}

#[kani::panics_only_if(c?)]
fn panics_only_if_try(c: Option<bool>) -> Option<u8> {
    c.map(u8::from)
}

#[kani::panics_if({ if c.is_none() { return None; } false })]
fn panics_if_return(c: Option<bool>) -> Option<u8> {
    c.map(u8::from)
}

#[kani::ensures(|r: &Option<u8>| old(c?) || r.is_some())]
fn ensures_old_try(c: Option<bool>) -> Option<u8> {
    c.map(u8::from)
}

#[kani::ensures(|r: &Option<u8>| (|| old(c.is_some_and(|b| b) || { return None; }))() || r.is_some())]
fn ensures_old_return_in_closure(c: Option<bool>) -> Option<u8> {
    c.map(u8::from)
}

#[kani::modifies({ let _ = c?; x })]
fn modifies_try(x: *mut u8, c: Option<bool>) -> Option<u8> {
    unsafe { *x = 1 };
    c.map(u8::from)
}
