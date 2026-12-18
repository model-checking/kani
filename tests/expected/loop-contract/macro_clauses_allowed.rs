// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z loop-contracts

//! Macros in the loop clauses that Kani evaluates in the function are allowed when the control
//! flow of their expansion stays inside the clause: a `break` to a labeled block or a loop of the
//! expansion, a `?` in a closure, and a call that does not return and that Kani reports as a
//! failure if it is reachable: a panic, a function that panics, and `std::process::exit`.

#![feature(stmt_expr_attributes, proc_macro_hygiene)]

macro_rules! pick {
    ($t:expr, $c:expr) => {
        'pick: {
            if $c {
                break 'pick $t;
            }
            $t
        }
    };
}

macro_rules! after_a_loop {
    ($t:expr) => {{
        let mut n: u8 = 0;
        loop {
            n += 1;
            if n == 2 {
                break;
            }
        }
        $t
    }};
}

macro_rules! or_panic {
    ($t:expr, $c:expr) => {{
        if $c {
            panic!("unreachable");
        }
        $t
    }};
}

fn fail() -> ! {
    panic!("unreachable");
}

macro_rules! or_stop {
    ($t:expr, $c:expr, $d:expr) => {{
        if $c {
            fail();
        }
        if $d {
            std::process::exit(1);
        }
        $t
    }};
}

macro_rules! first {
    ($e:expr) => {
        (|| -> Option<u8> { Some($e? & 0) })().unwrap_or(0)
    };
}

macro_rules! same {
    ($e:expr) => {
        $e
    };
}

#[kani::proof]
fn check() {
    let c: Option<u8> = kani::any();
    let mut i: u8 = 0;
    let mut j: u8 = 0;
    #[kani::loop_invariant(i <= 5 && j == i && on_entry(first!(c)) == 0 && prev(same!(i)) < 5)]
    #[kani::loop_modifies(pick!(&i, c.is_none()), after_a_loop!(&j))]
    while i < 5 {
        i += 1;
        j += 1;
    }
    assert!(i == 5 && j == 5);
}

#[kani::proof]
fn check_decreases() {
    let mut n: u8 = 5;
    #[kani::loop_invariant(n <= 5)]
    #[kani::loop_decreases(same!(n))]
    while n > 0 {
        n -= 1;
    }
    assert!(n == 0);
}

#[kani::proof]
fn check_panic_path() {
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 5)]
    #[kani::loop_modifies(or_panic!(&i, i > 100))]
    while i < 5 {
        i += 1;
    }
    assert!(i == 5);
}

#[kani::proof]
fn check_stop_paths() {
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 5)]
    #[kani::loop_modifies(or_stop!(&i, i > 100, i > 200))]
    while i < 5 {
        i += 1;
    }
    assert!(i == 5);
}
