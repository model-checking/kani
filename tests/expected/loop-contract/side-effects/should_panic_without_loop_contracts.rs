// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! A panic while Kani evaluates a loop contract expression is a failure of the clause, not the
//! panic that a `#[kani::should_panic]` harness expects, also without `-Z loop-contracts`. Kani
//! unwinds the loops then, but the loop contract macros still evaluate the arguments of
//! `on_entry` and `prev`, the targets of `loop_modifies` and the measure of `loop_decreases` in
//! the function. The program never evaluates these expressions, so it does not panic: it reaches
//! the read past the end of an array after the loop, which is undefined behavior. Kani used to
//! report each of these harnesses as
//! `VERIFICATION:- SUCCESSFUL (encountered one or more panics as expected)`, since every
//! execution ended at the panic in the clause.

#![feature(stmt_expr_attributes)]
#![feature(proc_macro_hygiene)]

fn always() -> bool {
    true
}

/// Reads one element past the end of `a`.
fn read_past_end(a: &[u8; 2]) -> u8 {
    let p = a.as_ptr().wrapping_add(2);
    unsafe { *p }
}

#[kani::proof]
#[kani::should_panic]
fn on_entry_panics() {
    let a = [1u8, 2];
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 2 && on_entry({ if always() { panic!("clause") }; 0u8 }) == 0)]
    while i < 2 {
        i += 1;
    }
    read_past_end(&a);
}

#[kani::proof]
#[kani::should_panic]
fn on_entry_index_out_of_bounds() {
    let a = [1u8, 2];
    let k: usize = std::hint::black_box(2);
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 2 && on_entry(a[k]) == 0)]
    while i < 2 {
        i += 1;
    }
    read_past_end(&a);
}

#[kani::proof]
#[kani::should_panic]
fn prev_panics() {
    let a = [1u8, 2];
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 2 && prev({ if always() { panic!("clause") }; i }) <= 2)]
    while i < 2 {
        i += 1;
    }
    read_past_end(&a);
}

#[kani::proof]
#[kani::should_panic]
fn loop_modifies_panics() {
    let a = [1u8, 2];
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 2)]
    #[kani::loop_modifies(&i, { if always() { panic!("clause") }; &raw const a })]
    while i < 2 {
        i += 1;
    }
    read_past_end(&a);
}

#[kani::proof]
#[kani::should_panic]
fn loop_decreases_panics() {
    let a = [1u8, 2];
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 2)]
    #[kani::loop_decreases({ if always() { panic!("clause") }; 2 - i })]
    while i < 2 {
        i += 1;
    }
    read_past_end(&a);
}
