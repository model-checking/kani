// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zstubbing

//! Kani detects a recursion through the stub of an extern function, and checks the contract by
//! induction. With `n < 1_000_000`, unwinding the recursion instead would not finish.

extern "C" {
    fn ext_step(n: u32) -> u32;
}

fn ext_step_stub(n: u32) -> u32 {
    if n == 0 { 0 } else { f(n - 1) + 1 }
}

#[kani::requires(n < 1_000_000)]
#[kani::ensures(|&r| r == n)]
fn f(n: u32) -> u32 {
    unsafe { ext_step(n) }
}

#[kani::proof_for_contract(f)]
#[kani::stub(ext_step, ext_step_stub)]
fn check_f() {
    let _ = f(kani::any());
}
