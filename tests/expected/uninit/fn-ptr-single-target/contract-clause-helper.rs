// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks -Z function-contracts -Z stubbing

#[inline(never)]
fn write_padded(ptr: *mut u128) -> bool {
    unsafe { *(ptr as *mut (u8, u32, u64)) = (4, 4, 4) };
    true
}

fn pre(ptr: *mut u128) -> bool {
    let f: fn(*mut u128) -> bool = write_padded;
    f(ptr)
}

fn replace_pre(ptr: *mut u128) -> bool {
    let f: fn(*mut u128) -> bool = write_padded;
    f(ptr)
}

#[kani::requires(match run_pre { Some(true) => pre(ptr), Some(false) => true, None => replace_pre(ptr) })]
#[kani::ensures(|_| run_pre != Some(false) || pre(ptr))]
fn contracted(ptr: *mut u128, run_pre: Option<bool>) {}

#[kani::proof_for_contract(contracted)]
fn check() {
    let mut value = 0u128;
    contracted(&raw mut value, Some(kani::any()));
    let _read = value;
}

#[kani::proof]
#[kani::stub_verified(contracted)]
fn replace() {
    contracted(&mut 0, None);
}
