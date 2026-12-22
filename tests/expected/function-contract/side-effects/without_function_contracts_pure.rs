// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Contract clauses without effects, verified without `-Z function-contracts`: Kani asserts the
//! contracts of the called functions, and the clause effect check, which also runs without the
//! option, accepts these clauses.

fn all_below(s: &[u8], limit: u8) -> bool {
    s.iter().all(|v| *v < limit)
}

#[kani::requires(all_below(s, 100))]
#[kani::ensures(|r: &u32| *r <= 4 * 100)]
fn sum(s: &[u8; 4]) -> u32 {
    s.iter().map(|v| *v as u32).sum()
}

#[kani::proof]
fn pure_clauses() {
    let a = [1u8, 2, 3, 4];
    assert!(sum(&a) == 10);
}

#[kani::requires(unsafe { *p } < u8::MAX)]
#[kani::ensures(|_| unsafe { *p } > 0)]
unsafe fn bump(p: *mut u8) {
    unsafe { *p += 1 };
}

#[kani::proof]
fn clauses_read_through_pointer() {
    let mut x: u8 = 1;
    unsafe { bump(&raw mut x) };
    assert!(x == 2);
}
