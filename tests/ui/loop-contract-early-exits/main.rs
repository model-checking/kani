// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z loop-contracts

//! Control flow that would leave the code that Kani generates for a loop clause is rejected: the
//! targets of `loop_modifies`, the measure of `loop_decreases` and the arguments of `on_entry` and
//! `prev` are evaluated in the function, before the loop, so a `?` there would return from the
//! function before the loop runs, and a `break` would leave the enclosing loop.

#![feature(stmt_expr_attributes, proc_macro_hygiene)]

fn invariant_try(c: Option<u8>) -> Option<u8> {
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= c?)]
    while i < 5 {
        i += 1;
    }
    Some(i)
}

fn on_entry_try(c: Option<u8>) -> Option<u8> {
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 5 && on_entry(c?) < 10)]
    while i < 5 {
        i += 1;
    }
    Some(i)
}

fn prev_return_in_closure(c: Option<u8>) -> Option<u8> {
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 5 && (|| prev({ if c.is_none() { return None; } i }) < i)())]
    while i < 5 {
        i += 1;
    }
    Some(i)
}

fn modifies_try(c: Option<u8>) -> Option<u8> {
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 5)]
    #[kani::loop_modifies({ let _ = c?; &i })]
    while i < 5 {
        i += 1;
    }
    Some(i)
}

fn decreases_break(c: bool) -> u8 {
    let mut n = 0;
    loop {
        let mut i: u8 = 0;
        #[kani::loop_invariant(i <= 5)]
        #[kani::loop_decreases(if c { break } else { 5 - i })]
        while i < 5 {
            i += 1;
        }
        n = i;
        break;
    }
    n
}

fn decreases_continue(c: bool) -> u8 {
    let mut n = 0;
    while n < 1 {
        n += 1;
        let mut i: u8 = 0;
        #[kani::loop_invariant(i <= 5)]
        #[kani::loop_decreases({ if c { continue; } 5 - i })]
        while i < 5 {
            i += 1;
        }
    }
    n
}

// A pattern guard is not an expression list: `matches!` is parsed as a pattern with its guard.
fn modifies_break_in_guard(c: bool) -> u8 {
    let mut n = 0;
    'outer: loop {
        let mut i: u8 = 0;
        #[kani::loop_invariant(i <= 5)]
        #[kani::loop_modifies({ let _ = matches!((), () if { if c { break 'outer; } true }); &i })]
        while i < 5 {
            i += 1;
        }
        n = i;
        break;
    }
    n
}

fn on_entry_continue_in_guard(c: bool) -> u8 {
    let mut n = 0;
    'outer: while n < 1 {
        n += 1;
        let mut i: u8 = 0;
        #[kani::loop_invariant(i <= 5 && on_entry(matches!((), () if { if c { continue 'outer; } true })))]
        while i < 5 {
            i += 1;
        }
    }
    n
}

// The arguments of this macro are not expressions, so they are checked token by token.
macro_rules! either {
    ($c:expr => $a:expr ; $b:expr) => {
        if $c { $a } else { $b }
    };
}

fn modifies_break_in_macro(c: bool) -> u8 {
    let mut n = 0;
    'outer: loop {
        let mut i: u8 = 0;
        #[kani::loop_invariant(i <= 5)]
        #[kani::loop_modifies(either!(c => break 'outer ; &i))]
        while i < 5 {
            i += 1;
        }
        n = i;
        break;
    }
    n
}

fn on_entry_continue_in_macro(c: bool) -> u8 {
    let mut n = 0;
    'outer: while n < 1 {
        n += 1;
        let mut i: u8 = 0;
        #[kani::loop_invariant(i <= 5 && on_entry(either!(c => continue 'outer ; i)) <= 5)]
        while i < 5 {
            i += 1;
        }
    }
    n
}

// The loop invariant moves `::on_entry` and `::prev` out of a closure as it does without `::`.
fn absolute_on_entry_in_closure(c: Option<u8>) -> Option<u8> {
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 5 && (|| ::on_entry(c?))() <= 255)]
    while i < 5 {
        i += 1;
    }
    Some(i)
}

fn absolute_prev_in_closure(c: Option<u8>) -> Option<u8> {
    let mut i: u8 = 0;
    #[kani::loop_invariant(i <= 5 && (|| ::prev(c?))() <= 255)]
    while i < 5 {
        i += 1;
    }
    Some(i)
}

#[kani::proof]
fn check() {
    let _ = invariant_try(kani::any());
    let _ = on_entry_try(kani::any());
    let _ = prev_return_in_closure(kani::any());
    let _ = modifies_try(kani::any());
    let _ = decreases_break(kani::any());
    let _ = decreases_continue(kani::any());
    let _ = modifies_break_in_guard(kani::any());
    let _ = on_entry_continue_in_guard(kani::any());
    let _ = modifies_break_in_macro(kani::any());
    let _ = on_entry_continue_in_macro(kani::any());
    let _ = absolute_on_entry_in_closure(kani::any());
    let _ = absolute_prev_in_closure(kani::any());
}
