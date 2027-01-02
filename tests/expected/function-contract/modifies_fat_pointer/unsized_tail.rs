// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts

//! A custom DST target covers the header and tail, but stops at the next field (#5321).

#[repr(C)]
struct Header<T: ?Sized> {
    len: u32,
    data: T,
}

#[kani::modifies(x)]
fn set_last(x: &mut Header<[u16]>) {
    x.len = 4;
    x.data[3] = 42;
}

#[kani::proof_for_contract(set_last)]
fn check_slice_tail() {
    let mut h = Header { len: 0, data: [0; 4] };
    set_last(&mut h);
}

#[kani::modifies(p)]
unsafe fn increment(p: *mut Header<dyn std::ops::AddAssign<u64>>) {
    unsafe { (*p).data += 1 }
}

#[kani::proof_for_contract(increment)]
fn check_dyn_tail() {
    // The u64 tail needs padding after the u32 header.
    let mut h = Header { len: 1, data: 0u64 };
    unsafe { increment(&mut h) }
}

#[repr(C)]
struct Pair {
    header: Header<[u8; 2]>,
    next: u32,
}

#[kani::modifies(x)]
fn write_next(x: &mut Header<[u8]>, next: &mut u32) {
    *next = 42;
}

#[kani::proof_for_contract(write_next)]
fn check_frame() {
    let mut pair = Pair { header: Header { len: 0, data: [0; 2] }, next: 0 };
    write_next(&mut pair.header, &mut pair.next);
}
