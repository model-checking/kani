// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! A pointer created by taking the address of a place behind a raw pointer points to memory whose
//! initialization is already tracked. Reading uninitialized memory through it must be reported at
//! the read, and a dereference that reads a pointer must still be checked.

use std::alloc::{Layout, alloc, dealloc};

#[repr(C)]
struct S {
    a: u32,
    b: u16,
}

#[kani::proof]
fn read_uninit_through_addr_of() {
    let layout = Layout::new::<u32>();
    unsafe {
        let p = alloc(layout) as *mut u32;
        let q: *const u32 = &raw const *p;
        let _v = *q; // ~ERROR: `*p` is uninitialized.
        dealloc(p as *mut u8, layout);
    }
}

#[kani::proof]
fn read_uninit_field_through_addr_of() {
    let layout = Layout::new::<S>();
    unsafe {
        let p = alloc(layout) as *mut S;
        (*p).a = 1;
        let q: *const u16 = &raw const (*p).b;
        let _v = *q; // ~ERROR: `(*p).b` is uninitialized.
        dealloc(p as *mut u8, layout);
    }
}

#[kani::proof]
fn addr_of_through_uninit_pointer() {
    let layout = Layout::new::<*const u32>();
    unsafe {
        let pp = alloc(layout) as *const *const u32;
        let q: *const u32 = &raw const **pp; // ~ERROR: reads the uninitialized pointer `*pp`.
        std::hint::black_box(q);
        dealloc(pp as *mut u8, layout);
    }
}
