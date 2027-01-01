// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! A `modifies` target that borrows a temporary is rejected by the borrow checker because the
//! temporary drops before `clause_effects_check` runs (matching `loop_modifies` in #5400).

static mut COUNT: u32 = 0;

struct Noisy;

impl Drop for Noisy {
    fn drop(&mut self) {
        unsafe { COUNT = 1 };
    }
}

#[kani::modifies(&Noisy)]
fn dangling_target() {}

#[kani::proof_for_contract(dangling_target)]
fn harness() {
    dangling_target();
}
