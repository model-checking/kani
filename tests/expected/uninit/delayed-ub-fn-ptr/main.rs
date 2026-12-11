// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! The points-to analysis behind the delayed UB checks follows calls through function pointers
//! into every function the program takes the address of. Each harness makes a cast between
//! pointees of different padding, so that the analysis runs.

/// Launder the pointer while keeping the address.
unsafe fn launder(ptr: *mut u128) -> *mut u128 {
    let c: *mut i128 = unsafe { std::mem::transmute(ptr) };
    c as usize as *mut u128
}

/// Write a value with padding through the pointer.
unsafe fn write_padded(ptr: *mut (u8, u32, u64)) {
    unsafe { *ptr = (4, 4, 4) };
}

/// Delayed UB: the pointer the call through a function pointer returns aliases `value`.
#[kani::proof]
fn delayed_ub_fn_ptr_laundered() {
    let mut value: u128 = 0;
    let f: unsafe fn(*mut u128) -> *mut u128 = launder;
    unsafe {
        let ptr = f(&mut value as *mut u128) as *mut (u8, u32, u64);
        *ptr = (4, 4, 4);
        assert!(value > 0); // UB: This reads a padding value!
    }
}

/// Delayed UB: the function called through a function pointer writes through its argument.
#[kani::proof]
fn delayed_ub_fn_ptr_write() {
    let mut value: u128 = 0;
    let f: unsafe fn(*mut (u8, u32, u64)) = write_padded;
    unsafe {
        f(&mut value as *mut _ as *mut (u8, u32, u64));
        assert!(value > 0); // UB: This reads a padding value!
    }
}

/// Function pointers stored in a static and in a constant.
static LAUNDER: unsafe fn(*mut u128) -> *mut u128 = launder;
const LAUNDER_TABLE: [unsafe fn(*mut u128) -> *mut u128; 1] = [launder];

/// Delayed UB: the pointer the call through a function pointer in a static returns aliases
/// `value`.
#[kani::proof]
fn delayed_ub_fn_ptr_static() {
    let mut value: u128 = 0;
    unsafe {
        let ptr = LAUNDER(&mut value as *mut u128) as *mut (u8, u32, u64);
        *ptr = (4, 4, 4);
        assert!(value > 0); // UB: This reads a padding value!
    }
}

/// Delayed UB: the pointer the call through a function pointer in a constant returns aliases
/// `value`.
#[kani::proof]
fn delayed_ub_fn_ptr_const() {
    let mut value: u128 = 0;
    let i: usize = kani::any_where(|i| *i < LAUNDER_TABLE.len());
    unsafe {
        let ptr = LAUNDER_TABLE[i](&mut value as *mut u128) as *mut (u8, u32, u64);
        *ptr = (4, 4, 4);
        assert!(value > 0); // UB: This reads a padding value!
    }
}

/// No UB: the function called through a function pointer only reads.
#[kani::proof]
fn fn_ptr_no_ub() {
    let mut pair: (u8, u16) = (0, 0);
    unsafe { *(&raw mut pair as *mut u32) = 0 };
    let f: fn(u32) -> u32 = u32::wrapping_neg;
    let x: u32 = kani::any();
    assert_eq!(f(x), x.wrapping_neg());
}

/// A closure coerced to a function pointer is called through a shim, which the analysis does not
/// follow: the call is unsupported.
#[kani::proof]
fn fn_ptr_closure_unsupported() {
    let mut pair: (u8, u16) = (0, 0);
    unsafe { *(&raw mut pair as *mut u32) = 0 };
    let f: fn(u32) -> u32 = |x| x.wrapping_add(1);
    let x: u32 = kani::any();
    assert_eq!(f(x), x.wrapping_add(1));
}

/// No UB: a trait object coercion, whose vtable holds the address of drop glue (a shim), does not
/// keep the analysis from following calls through function pointers.
#[kani::proof]
fn fn_ptr_with_trait_object() {
    let mut pair: (u8, u16) = (0, 0);
    unsafe { *(&raw mut pair as *mut u32) = 0 };
    let d: &dyn std::fmt::Debug = &pair.0;
    std::hint::black_box(d);
    let f: fn(u32) -> u32 = u32::wrapping_neg;
    let x: u32 = kani::any();
    assert_eq!(f(x), x.wrapping_neg());
}

/// A function pointer of a foreign ABI may point to a function foreign code took the address of:
/// the call is unsupported.
#[kani::proof]
fn fn_ptr_c_abi_unsupported() {
    extern "C" fn neg(x: u32) -> u32 {
        x.wrapping_neg()
    }
    let mut pair: (u8, u16) = (0, 0);
    unsafe { *(&raw mut pair as *mut u32) = 0 };
    let f: extern "C" fn(u32) -> u32 = neg;
    let x: u32 = kani::any();
    assert_eq!(f(x), x.wrapping_neg());
}

unsafe extern "C" {
    fn memcpy(
        dst: *mut std::ffi::c_void,
        src: *const std::ffi::c_void,
        n: usize,
    ) -> *mut std::ffi::c_void;
}

/// Kani does not model the effect of a foreign function on memory: a call through a function
/// pointer that may point to one is unsupported.
#[kani::proof]
fn fn_ptr_foreign_unsupported() {
    let mut value: u128 = 0;
    let padded: (u8, u32, u64) = (4, 4, 4);
    let f: unsafe fn(*mut u128) -> *mut u128 = launder;
    let g: unsafe extern "C" fn(
        *mut std::ffi::c_void,
        *const std::ffi::c_void,
        usize,
    ) -> *mut std::ffi::c_void = memcpy;
    unsafe {
        let ptr = f(&mut value as *mut u128);
        g(ptr as *mut _, &padded as *const _ as *const _, 16);
        assert!(value > 0); // UB: This reads a padding value!
    }
}
