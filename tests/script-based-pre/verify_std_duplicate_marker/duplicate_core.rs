// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
/// Code injected into `core` for `kani verify-std`: the Kani library, and a function of `core`
/// that copies the marker of the `kani::assert` hook.
#[cfg(kani)]
kani_core::kani_lib!(core);

#[cfg(kani)]
#[unstable(feature = "kani", issue = "none")]
pub mod verify_duplicate {
    use crate::kani;

    #[kanitool::fn_marker = "AssertHook"]
    #[inline(never)]
    fn my_assert(_cond: bool, _msg: &'static str) {}

    /// Kani used to apply the hook to `my_assert` only, so `kani::assert` checked nothing and
    /// this harness verified.
    #[kani::proof]
    fn assert_false() {
        kani::assert(false, "always fails");
    }

    #[kani::proof]
    fn uses_my_assert() {
        my_assert(true, "");
    }
}
