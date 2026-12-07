// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
/// Regression test for `for`-loop contracts under `kani verify-std`, where `KaniIter` lives in
/// `core::kani` rather than the standalone `kani` crate.
#[cfg(kani)]
kani_core::kani_lib!(core);

#[cfg(kani)]
#[unstable(feature = "kani", issue = "none")]
pub mod verify_for_loop {
    use crate::kani;

    #[kani::proof]
    fn check_true_pattern_inv() {
        let mut last = 0u32;
        #[kani::loop_invariant(
            x < 4 && (kani::index == 0 || x + 1 == kani::index as u32) && last == x
        )]
        #[kani::loop_modifies(&last)]
        for x in 0u32..4 {
            last = x;
        }
        assert!(last == 3);
    }

    #[kani::proof]
    fn check_false_pattern_inv() {
        let mut sum = 0u32;
        #[kani::loop_invariant(x == 0)]
        #[kani::loop_modifies(&sum)]
        for x in 0u32..4 {
            sum = sum.wrapping_add(x);
        }
    }

    #[kani::proof]
    fn check_for_loop_tuple() {
        let mut sum: u32 = 0;
        let a: [(u8, u8); 4] = kani::any();
        #[kani::loop_invariant(sum <= (kani::index as u32 * u8::MAX as u32 * 2))]
        #[kani::loop_modifies(&sum)]
        for (i, j) in a {
            sum = sum + (i as u32) + (j as u32);
        }
        assert!(sum <= 8 * u8::MAX as u32);
    }
}
