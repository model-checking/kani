// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z print-formatting

//! With `-Z print-formatting`, the print macros run the `Display` and `Debug` implementations of
//! their arguments, so undefined behavior in them is reported. Miri reports undefined behavior in
//! each of the first four harnesses, inside the formatting code, and std panics in the fifth.

use std::fmt;

/// A dangling reference read only by `<&i32 as Display>::fmt`.
#[kani::proof]
fn display_through_dangling_reference() {
    let v = 5i32;
    let mut r: &i32 = &v;
    let freed = Box::into_raw(Box::new(7i32));
    unsafe { drop(Box::from_raw(freed)) };
    unsafe { (&raw mut r).cast::<*const i32>().write(freed) };
    println!("{r}");
}

/// A dangling reference read only by `<&u8 as Debug>::fmt`.
#[kani::proof]
fn debug_through_dangling_reference() {
    let v = 5u8;
    let mut r: &u8 = &v;
    let freed = Box::into_raw(Box::new(7u8));
    unsafe { drop(Box::from_raw(freed)) };
    unsafe { (&raw mut r).cast::<*const u8>().write(freed) };
    println!("{r:?}");
}

/// A boxed `dyn Display` that holds a `&str` into a dropped `String`.
#[kani::proof]
fn boxed_dyn_display_of_freed_str() {
    let s = String::from("hello");
    let b: Box<dyn fmt::Display> =
        Box::new(unsafe { std::mem::transmute::<&str, &'static str>(s.as_str()) });
    drop(s);
    println!("{b}");
}

struct Wrapper(*const u32);

impl fmt::Display for Wrapper {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", unsafe { *self.0 })
    }
}

/// A user `Display` implementation that reads freed memory.
#[kani::proof]
fn user_display_reads_freed_memory() {
    let p = Box::into_raw(Box::new(3u32));
    unsafe { drop(Box::from_raw(p)) };
    eprintln!("{}", Wrapper(p));
}

struct Bad;

impl fmt::Display for Bad {
    fn fmt(&self, _f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Err(fmt::Error)
    }
}

/// A `Display` implementation that returns an error: `println!` panics, as in std.
#[kani::proof]
fn display_returns_an_error() {
    println!("{}", Bad);
}

#[derive(Debug)]
struct Point {
    x: i32,
    y: u8,
}

/// Valid arguments format without failures.
#[kani::proof]
fn valid_arguments() {
    let n = 42u32;
    let s = String::from("ok");
    print!("{n} ");
    println!("{s} {:?}", Point { x: -1, y: 2 });
    eprint!("{}", 'c');
    eprintln!();
}
