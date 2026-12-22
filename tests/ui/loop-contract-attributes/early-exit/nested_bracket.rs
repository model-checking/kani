// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zloop-contracts

//! The MIR check behind the type checks of the contract macros: an evaluation without a guard
//! whose code reaches the start of another evaluation of the same body was left before its end,
//! e.g. by a `break` to an outer loop after which a loop contract evaluates its expressions. This
//! test writes the brackets of the loop contract macros by hand, since the macros reject such an
//! exit before.

fn run(c: bool) {
    loop {
        kani::internal::enter_contract_clause();
        if c {
            break;
        }
        kani::internal::clause_effects_check(());
        kani::internal::exit_contract_clause();
        break;
    }
    kani::internal::enter_contract_clause();
    kani::internal::clause_effects_check(());
    kani::internal::exit_contract_clause();
}

#[kani::proof]
fn check() {
    run(kani::any());
}
