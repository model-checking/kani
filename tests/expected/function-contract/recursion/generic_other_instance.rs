// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! A call to another monomorphization of a generic function is not a re-entry, so Kani does
//! not assume its contract (#5017). `f` keeps the deprecated `#[kani::recursion]` of the
//! reproducer of #5017: the attribute has no effect. `f::<u16>` returns 1, so the contract `*r == 0` is false
//! for `f::<u8>`, which returns `f::<u16>(x)`. In `g`, the other instance is itself recursive:
//! its recursion is unwound, since the harness does not check its contract, so the harness
//! needs a bound.

#[kani::ensures(|r| *r == 0)]
#[kani::recursion]
fn f<T>(x: u32) -> u32 {
    if core::mem::size_of::<T>() == 1 { f::<u16>(x) } else { 1 }
}

#[kani::proof_for_contract(f)]
fn check_f_u8() {
    f::<u8>(kani::any());
}

#[kani::requires(x < 3)]
#[kani::ensures(|r| *r == 0)]
fn g<T>(x: u32) -> u32 {
    if core::mem::size_of::<T>() == 1 {
        g::<u16>(x)
    } else if x == 0 {
        1
    } else {
        g::<T>(x - 1)
    }
}

#[kani::proof_for_contract(g)]
#[kani::unwind(5)]
fn check_g_u8() {
    g::<u8>(kani::any());
}
