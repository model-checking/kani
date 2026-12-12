// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! Taking the address of a place behind a raw pointer (`&raw const *p`, `&raw mut (*p).f`) reads
//! none of the memory the place occupies, so it is not undefined behavior even when that memory is
//! uninitialized. Miri accepts each of these harnesses.

use std::alloc::{Layout, alloc, dealloc};
use std::mem::MaybeUninit;

#[repr(C)]
struct S {
    a: u32,
    b: u16,
}

#[derive(Clone, Copy)]
union U {
    a: u32,
    b: [u8; 4],
}

#[kani::proof]
fn addr_of_uninit_pointee() {
    let layout = Layout::new::<u32>();
    unsafe {
        let p = alloc(layout) as *mut u32;
        let q: *const u32 = &raw const *p;
        p.write(7);
        assert!(*q == 7);
        dealloc(p as *mut u8, layout);
    }
}

#[kani::proof]
fn addr_of_uninit_field() {
    let layout = Layout::new::<S>();
    unsafe {
        let p = alloc(layout) as *mut S;
        let q: *mut u16 = &raw mut (*p).b;
        q.write(3);
        assert!(*q == 3);
        dealloc(p as *mut u8, layout);
    }
}

#[kani::proof]
fn addr_of_uninit_union_field() {
    let layout = Layout::new::<U>();
    unsafe {
        let p = alloc(layout) as *mut U;
        let q: *const u32 = &raw const (*p).a;
        (*p).a = 5;
        assert!(*q == 5);
        dealloc(p as *mut u8, layout);
    }
}

#[kani::proof]
fn addr_of_local_uninit_union_field() {
    let mut u = MaybeUninit::<U>::uninit();
    let p = u.as_mut_ptr();
    unsafe {
        let q: *mut [u8; 4] = &raw mut (*p).b;
        q.write([1, 2, 3, 4]);
        assert!((*q)[3] == 4);
    }
}

#[kani::proof]
fn addr_of_initialized_local_union_field() {
    let u = U { a: 0x0403_0201 };
    let q: *const [u8; 4] = &raw const u.b;
    assert!(unsafe { *q } == 0x0403_0201u32.to_ne_bytes());
}
