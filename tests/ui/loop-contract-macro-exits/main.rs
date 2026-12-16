// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z loop-contracts

//! Control flow that a macro expands to in a loop clause that Kani evaluates in the function,
//! before or in the loop, is rejected: it would leave the function, the loop or an enclosing loop
//! before the loop runs. The checks of the macros cannot see it, so the compiler reports it. So is a
//! call that does not return and that Kani does not report as a failure, such as the C library's
//! `exit`, which would end the path before the loop.

#![feature(stmt_expr_attributes, proc_macro_hygiene)]

macro_rules! or_break {
    ($t:expr) => {{
        if true {
            break;
        }
        $t
    }};
}

macro_rules! or_continue {
    ($t:expr) => {{
        if true {
            continue;
        }
        $t
    }};
}

macro_rules! or_leave {
    ($l:lifetime, $t:expr) => {{
        if true {
            break $l;
        }
        $t
    }};
}

macro_rules! or_return {
    ($v:expr, $t:expr) => {{
        if true {
            return $v;
        }
        $t
    }};
}

unsafe extern "C" {
    fn exit(code: i32) -> !;
}

macro_rules! or_exit {
    ($t:expr) => {{
        if true {
            unsafe { exit(0) };
        }
        $t
    }};
}

macro_rules! get {
    ($e:expr) => {
        $e?
    };
}

fn modifies_break() {
    loop {
        let mut i: u8 = 0;
        #[kani::loop_invariant(i <= 3)]
        #[kani::loop_modifies(or_break!(&i))]
        while i < 3 {
            i += 1;
        }
        assert!(i == 3);
        break;
    }
}

fn modifies_continue() {
    let mut rounds: u8 = 0;
    while rounds < 2 {
        rounds += 1;
        let mut i: u8 = 0;
        #[kani::loop_invariant(i <= 3)]
        #[kani::loop_modifies(&rounds, or_continue!(&i))]
        while i < 3 {
            i += 1;
        }
        assert!(i == 3);
    }
}

fn modifies_labeled_break() {
    'blk: {
        let mut i: u8 = 0;
        #[kani::loop_invariant(i <= 3)]
        #[kani::loop_modifies(or_leave!('blk, &i))]
        while i < 3 {
            i += 1;
        }
        assert!(i == 3);
    }
}

fn modifies_foreign_exit() {
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 3)]
    #[kani::loop_modifies(or_exit!(&i))]
    while i < 3 {
        i += 1;
    }
    assert!(i == 3);
}

fn decreases_return() {
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 3)]
    #[kani::loop_decreases(or_return!((), 3 - i))]
    while i < 3 {
        i += 1;
    }
    assert!(i == 3);
}

fn on_entry_try(c: Option<u8>) -> Option<u8> {
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 3 && on_entry(get!(c)) < 10)]
    while i < 3 {
        i += 1;
    }
    Some(i)
}

fn for_on_entry_try(c: Option<u8>) -> Option<u8> {
    let mut sum: u8 = 0;
    #[kani::loop_invariant(sum <= 3 && on_entry(get!(c)) < 10)]
    for _ in [1u8, 1, 1] {
        sum += 1;
    }
    Some(sum)
}

fn prev_try(c: Option<u8>) -> Option<u8> {
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 3 && prev(get!(c)) < 10)]
    while i < 3 {
        i += 1;
    }
    Some(i)
}

fn invariant_return_with_prev() -> bool {
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 3 && prev(i) < 3 && or_return!(true, true))]
    while i < 3 {
        i += 1;
    }
    false
}

#[kani::proof]
fn check() {
    modifies_break();
    modifies_continue();
    modifies_labeled_break();
    modifies_foreign_exit();
    decreases_return();
    let _ = on_entry_try(kani::any());
    let _ = for_on_entry_try(kani::any());
    let _ = prev_try(kani::any());
    let _ = invariant_return_with_prev();
}
