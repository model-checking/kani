// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Functions of the program that look like functions of the Kani library: one in a module whose
//! path contains `kani::mem_init::`, one with the `kanitool::fn_marker` of a Kani model, and one
//! with the marker of a Kani hook. They are ordinary functions, so the clause effect check
//! instruments them, and the write of each precondition is reported. Kani used to skip the
//! bodies of the first two, and to remove the check of the third precondition, which it took for
//! a call of a hook. So the three harnesses passed, although `f`, `g` and `h` return 0 when the
//! program runs.

static mut X: u32 = 0;

mod util {
    pub mod kani {
        pub mod mem_init {
            #[inline(never)]
            pub fn bump() -> bool {
                unsafe { super::super::super::X += 1 };
                true
            }
        }
    }
}

#[inline(never)]
#[kanitool::fn_marker = "RunContractModel"]
fn bump_model() -> bool {
    unsafe { X += 1 };
    true
}

#[inline(never)]
#[kanitool::fn_marker = "CheckHook"]
fn bump_hook() -> bool {
    unsafe { X += 1 };
    true
}

#[kani::requires(util::kani::mem_init::bump())]
fn f() -> u32 {
    unsafe { X }
}

#[kani::requires(bump_model())]
fn g() -> u32 {
    unsafe { X }
}

#[kani::requires(bump_hook())]
fn h() -> u32 {
    unsafe { X }
}

#[kani::proof]
fn module_path() {
    assert_eq!(f(), 1);
}

#[kani::proof]
fn model_marker() {
    assert_eq!(g(), 1);
}

#[kani::proof]
fn hook_marker() {
    assert_eq!(h(), 1);
}
