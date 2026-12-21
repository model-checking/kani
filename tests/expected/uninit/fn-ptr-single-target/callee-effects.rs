// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// compile-flags: --edition 2021
// kani-flags: -Z uninit-checks

#[inline(never)]
fn write<const FULL: bool>(ptr: *mut u128) {
    unsafe {
        *(ptr as *mut (u8, u32, u64)) = (4, 4, 4);
        if FULL {
            *ptr = 7;
        }
    }
}

const WRITE: fn(*mut u128) = write::<false>;
const WRITE_FULL: fn(*mut u128) = write::<true>;

trait Writer {
    const WRITE: fn(*mut u128);
}

struct Buffer<const FULL: bool>;

impl<const FULL: bool> Writer for Buffer<FULL> {
    const WRITE: fn(*mut u128) = write::<FULL>;
}

#[inline(never)]
fn write_with<W: Writer>(ptr: *mut u128) {
    (W::WRITE)(ptr)
}

fn read_own() -> u128 {
    let mut value = 0u128;
    write::<false>(&raw mut value);
    value
}

fn read_own_initialized() -> u128 {
    let mut value = 0u128;
    write::<true>(&raw mut value);
    value
}

fn write_and_return<const FULL: bool>(value: &mut u128) -> &mut u128 {
    write::<FULL>(value as *mut u128);
    value
}

#[kani::proof]
fn local_reify_late_read() {
    let mut value = 0u128;
    let write: fn(*mut u128) = write::<false>;
    write(&raw mut value);
    let _read: u128 = value;
}

#[kani::proof]
fn const_late_read() {
    let mut value = 0u128;
    WRITE(&raw mut value);
    let _read: u128 = value;
}

#[kani::proof]
fn assoc_const_late_read() {
    let mut value = 0u128;
    write_with::<Buffer<false>>(&raw mut value);
    let _read: u128 = value;
}

#[kani::proof]
fn callee_reads_own() {
    let read: fn() -> u128 = read_own;
    let _read = read();
}

#[kani::proof]
fn returned_alias_late_read() {
    let mut value = 0u128;
    let write: fn(&mut u128) -> &mut u128 = write_and_return::<false>;
    let _read = *write(&mut value);
}

#[kani::proof]
fn initialized_callers() {
    let (mut local, mut constant, mut associated) = (0u128, 0u128, 0u128);
    let init: fn(*mut u128) = write::<true>;
    init(&raw mut local);
    WRITE_FULL(&raw mut constant);
    write_with::<Buffer<true>>(&raw mut associated);
    assert_eq!((local, constant, associated), (7, 7, 7));
}

#[kani::proof]
fn initialized_callee_and_alias() {
    let read: fn() -> u128 = read_own_initialized;
    assert_eq!(read(), 7);

    let mut value = 0u128;
    let return_alias: fn(&mut u128) -> &mut u128 = write_and_return::<true>;
    assert_eq!(*return_alias(&mut value), 7);
}

#[kani::proof]
fn repeated_calls_uninitialized() {
    let (mut first, mut second) = (0u128, 0u128);
    let write: fn(*mut u128) = write::<false>;
    write(&raw mut first);
    write(&raw mut second);
    let _read = second;
}

#[kani::proof]
fn repeated_calls_initialized() {
    let mut value = 0u128;
    let write: fn(*mut u128) = write::<false>;
    write(&raw mut value);
    write(&raw mut value);
    value = 42;
    assert!(value == 42);
}
