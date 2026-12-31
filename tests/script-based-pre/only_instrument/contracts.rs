// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

#[kani::requires(*x < 100)]
#[kani::modifies(x)]
fn increment(x: &mut u32) {
    *x += 1;
}

#[kani::modifies(x)]
fn increment_and_reset(x: &mut u32, y: &mut u32) {
    *x = x.wrapping_add(1);
    *y = 0;
}

#[kani::proof_for_contract(increment)]
fn check_increment() {
    let mut x = kani::any();
    increment(&mut x);
}

#[kani::proof_for_contract(increment_and_reset)]
fn check_increment_and_reset() {
    let mut x = kani::any();
    let mut y = kani::any();
    increment_and_reset(&mut x, &mut y);
}

#[kani::proof]
#[kani::unwind(3)]
fn check_loop() {
    let n: u8 = kani::any();
    kani::assume(n <= 2);
    let mut i = 0;
    while i < n {
        i += 1;
    }
    assert!(i == n);
}
