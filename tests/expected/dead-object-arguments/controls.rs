// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Checks that ending the lifetime of parameters when a function returns causes no false alarm:
//! pointers to a parameter used while the function runs, values moved out of a parameter, the
//! pointee of a reference parameter, live frames of a recursion, closures and shims, and unsized
//! parameters passed by value.

#![feature(unsized_fn_params)]
#![allow(internal_features)]

#[inline(never)]
fn read_own_param(v: u32) -> u32 {
    let p = &raw const v;
    unsafe { *p }
}

#[kani::proof]
fn use_inside() {
    assert_eq!(read_own_param(5), 5);
}

#[inline(never)]
fn read_through(p: *const u32) -> u32 {
    unsafe { *p }
}

#[inline(never)]
fn bump(p: *mut u32) {
    unsafe { *p += 1 };
}

/// The callees use the pointer while the function still runs.
#[inline(never)]
fn pass_own_addr(mut v: u32) -> u32 {
    bump(&raw mut v);
    read_through(&raw const v)
}

#[kani::proof]
fn use_in_callee() {
    assert_eq!(pass_own_addr(5), 6);
}

#[inline(never)]
fn into_box(v: u32) -> Box<u32> {
    let p = &raw const v;
    let b = Box::new(v);
    assert_eq!(unsafe { *p }, 5);
    b
}

#[kani::proof]
fn moved_into_box() {
    let b = into_box(5);
    assert_eq!(*b, 5);
}

#[inline(never)]
fn pass_through(v: Vec<u8>) -> Vec<u8> {
    let p = &raw const v;
    assert_eq!(unsafe { (&*p).len() }, 2);
    v
}

#[kani::proof]
fn moved_out_by_return() {
    let v = pass_through(vec![1, 2]);
    assert_eq!(v[1], 2);
}

#[inline(never)]
fn into_closure(v: u32) -> impl Fn() -> u32 {
    let p = &raw const v;
    assert_eq!(unsafe { *p }, 5);
    move || v + 1
}

#[kani::proof]
fn moved_into_closure() {
    let c = into_closure(5);
    assert_eq!(c(), 6);
}

#[inline(never)]
fn consume(v: Vec<u8>) -> usize {
    v.len()
}

#[inline(never)]
fn move_into_callee(v: Vec<u8>) -> usize {
    let p = &raw const v;
    let n = unsafe { (&*p).len() };
    n + consume(v)
}

#[kani::proof]
fn moved_into_callee() {
    assert_eq!(move_into_callee(vec![1, 2]), 4);
}

#[inline(never)]
fn drop_early(v: Vec<u8>) -> usize {
    let n = {
        let p = &raw const v;
        unsafe { (&*p).len() }
    };
    drop(v);
    n
}

#[kani::proof]
fn dropped_before_return() {
    assert_eq!(drop_early(vec![1, 2, 3]), 3);
}

static mut LAST_DROPPED: u32 = 0;

/// Keeps the value, not the address, of what it drops.
struct KeepsValue(u32);

impl Drop for KeepsValue {
    fn drop(&mut self) {
        unsafe { LAST_DROPPED = self.0 };
    }
}

#[inline(never)]
fn drop_param(k: KeepsValue) {
    let _ = k.0;
}

#[kani::proof]
fn dropped_param() {
    drop_param(KeepsValue(5));
    assert_eq!(unsafe { LAST_DROPPED }, 5);
}

#[inline(never)]
fn addr_of_pointee(r: &mut [u32; 2]) -> *mut u32 {
    &raw mut r[1]
}

#[kani::proof]
fn pointee_after_return() {
    let mut a = [1u32, 2];
    let p = addr_of_pointee(&mut a);
    unsafe { *p = 3 };
    assert_eq!(a[1], 3);
}

/// Each frame reads its own parameter after the recursive call returns.
#[inline(never)]
fn sum_down(n: u32, acc: u32) -> u32 {
    let p = &raw const acc;
    let rest = if n == 0 { 0 } else { sum_down(n - 1, acc + 1) };
    (unsafe { *p }) + rest
}

#[kani::proof]
#[kani::unwind(5)]
fn recursion_keeps_live_frames() {
    assert_eq!(sum_down(3, 0), 6);
}

#[kani::proof]
#[kani::unwind(4)]
fn calls_in_loop() {
    let mut s = 0;
    for i in 0..3 {
        s += read_own_param(i);
    }
    assert_eq!(s, 3);
}

#[kani::proof]
fn fn_once_closure() {
    let v = vec![1u8, 2];
    let c = move || {
        let p = &raw const v;
        let n = unsafe { (&*p).len() };
        drop(v);
        n
    };
    assert_eq!(c(), 2);
}

#[kani::proof]
fn boxed_fn_once() {
    let v = vec![1u8, 2, 3];
    let f: Box<dyn FnOnce() -> Vec<u8>> = Box::new(move || {
        let p = &raw const v;
        assert_eq!(unsafe { (&*p).len() }, 3);
        v
    });
    assert_eq!(f()[2], 3);
}

fn apply<F: FnOnce(u32) -> u32>(f: F, v: u32) -> u32 {
    f(v)
}

#[track_caller]
#[inline(never)]
fn read_own_param_track_caller(v: u32) -> u32 {
    let p = &raw const v;
    unsafe { *p }
}

#[kani::proof]
fn shims() {
    let fn_ptr: fn(u32) -> u32 = read_own_param;
    let track_caller_ptr: fn(u32) -> u32 = read_own_param_track_caller;
    let closure = |v: u32| {
        let p = &raw const v;
        unsafe { *p }
    };
    let sum =
        apply(fn_ptr, 1) + apply(track_caller_ptr, 2) + apply(closure, 3) + apply(&closure, 4);
    assert_eq!(sum, 10);
}

trait Second {
    fn second(self: Box<Self>) -> u32;
}

#[derive(Clone, Copy)]
struct Pair(u32, u32);

impl Pair {
    #[inline(never)]
    fn second_by_value(self) -> u32 {
        let p = &raw const self.1;
        unsafe { *p }
    }
}

impl Second for Pair {
    fn second(self: Box<Self>) -> u32 {
        let p = &raw const self.1;
        unsafe { *p }
    }
}

#[kani::proof]
fn self_by_value() {
    let pair = Pair(1, 2);
    let boxed: Box<dyn Second> = Box::new(pair);
    assert_eq!(pair.second_by_value() + boxed.second(), 4);
}

#[inline(never)]
fn unsized_len(s: [u8]) -> usize {
    let p = &raw const s;
    unsafe { (&*p).len() }
}

#[kani::proof]
fn unsized_param() {
    let b: Box<[u8]> = Box::new([1, 2, 3]);
    assert_eq!(unsized_len(*b), 3);
}

#[inline(never)]
fn addr_of_unit(u: ()) -> *const () {
    &raw const u
}

/// A zero-sized read is valid through any non-null, aligned pointer.
#[kani::proof]
fn zero_sized_param_after_return() {
    let p = addr_of_unit(());
    let _v: () = unsafe { *p };
}
