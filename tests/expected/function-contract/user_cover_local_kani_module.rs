// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! An item of the local crate prints without the crate name, so a user module `kani::internal`
//! at the root of the crate has the same path as Kani's own `kani::internal`. A user cover in
//! such a module, with the text of an internal cover of a contract check, used to be taken for
//! that internal cover: the satisfied one was left out of the results and the counts, and the
//! unsatisfiable one made a plain proof fail as vacuous. Kani's internal covers have a location
//! without a file, so these are user covers.

extern crate kani as kani_lib;

pub mod kani {
    pub mod internal {
        pub fn contract_check_mode(x: u8) {
            crate::kani_lib::cover(
                x == 3,
                "proof_for_contract: an execution reaches the contract check",
            );
        }

        pub fn contract_precondition_holds(x: u8) {
            crate::kani_lib::cover(
                x > 3 && x < 3,
                "proof_for_contract: an execution satisfies the precondition of the contract",
            );
        }
    }
}

mod harnesses {
    #[kani_lib::proof]
    fn local_cover_sat() {
        crate::kani::internal::contract_check_mode(kani_lib::any());
    }

    #[kani_lib::proof]
    fn local_cover_unsat() {
        crate::kani::internal::contract_precondition_holds(kani_lib::any());
    }
}
