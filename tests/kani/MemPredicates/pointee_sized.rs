// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z mem-predicates
//! Check that the memory predicates can be called from code that is generic over
//! `T: PointeeSized`, and that they still take the size and alignment of the concrete type
//! into account.
#![feature(sized_hierarchy)]

extern crate kani;

use kani::mem::{
    can_dereference, can_read_unaligned, can_write, can_write_unaligned, checked_align_of_raw,
    checked_size_of_raw, is_inbounds,
};
use std::marker::PointeeSized;

fn size_of_raw<T: PointeeSized>(ptr: *const T) -> Option<usize> {
    checked_size_of_raw(ptr)
}

fn align_of_raw<T: PointeeSized>(ptr: *const T) -> Option<usize> {
    checked_align_of_raw(ptr)
}

fn inbounds<T: PointeeSized>(ptr: *const T) -> bool {
    is_inbounds(ptr)
}

fn readable<T: PointeeSized>(ptr: *const T) -> bool {
    can_dereference(ptr)
}

fn readable_unaligned<T: PointeeSized>(ptr: *const T) -> bool {
    can_read_unaligned(ptr)
}

fn writable<T: PointeeSized>(ptr: *mut T) -> bool {
    can_write(ptr)
}

fn writable_unaligned<T: PointeeSized>(ptr: *const T) -> bool {
    can_write_unaligned(ptr)
}

mod valid {
    use super::*;

    #[kani::proof]
    fn check_sized() {
        let mut var: u32 = kani::any();
        assert!(readable(&var as *const u32));
        assert!(readable_unaligned(&var as *const u32));
        assert!(writable(&mut var as *mut u32));
        assert!(writable_unaligned(&var as *const u32));
    }

    #[kani::proof]
    fn check_slice() {
        let mut array: [u16; 4] = kani::any();
        let len: usize = kani::any_where(|len| *len <= 4);
        let slice = std::ptr::slice_from_raw_parts_mut(array.as_mut_ptr(), len);
        assert!(readable(slice as *const [u16]));
        assert!(writable(slice));
    }

    #[kani::proof]
    fn check_size_and_align() {
        let var: u32 = kani::any();
        let ptr = &var as *const u32;
        assert_eq!(size_of_raw(ptr), Some(4));
        assert_eq!(align_of_raw(ptr), Some(4));
        assert!(inbounds(ptr));

        let array: [u16; 4] = kani::any();
        let len: usize = kani::any_where(|len| *len <= 4);
        let slice = std::ptr::slice_from_raw_parts(array.as_ptr(), len);
        assert_eq!(size_of_raw(slice), Some(2 * len));
        assert_eq!(align_of_raw(slice), Some(2));
        assert!(inbounds(slice));
    }

    #[kani::proof]
    fn check_str() {
        let s = "verify";
        assert!(readable(s as *const str));
    }

    // `can_dereference` cannot check the validity of a `dyn` value yet, so only the write
    // predicates are checked here.
    #[kani::proof]
    fn check_dyn() {
        let mut var: u64 = kani::any();
        let ptr: *mut dyn PartialEq<u64> = &mut var as *mut _;
        assert!(writable(ptr));
        assert!(writable_unaligned(ptr as *const dyn PartialEq<u64>));
    }
}

mod invalid {
    use super::*;

    #[kani::proof]
    fn check_out_of_bounds() {
        let array: [u32; 4] = kani::any();
        let one_past_end = array.as_ptr().wrapping_add(4);
        assert!(!readable(one_past_end));
        assert!(!readable_unaligned(one_past_end));
    }

    #[kani::proof]
    fn check_too_small() {
        let mut var: u8 = kani::any();
        let ptr = &mut var as *mut u8 as *mut u32;
        assert!(!readable(ptr as *const u32));
        assert!(!writable(ptr));
        assert!(!readable_unaligned(ptr as *const u32));
        assert!(!writable_unaligned(ptr as *const u32));
    }

    #[kani::proof]
    fn check_misaligned() {
        let mut array: [u32; 2] = kani::any();
        let ptr = array.as_mut_ptr().cast::<u8>().wrapping_add(1).cast::<u32>();
        assert!(!readable(ptr as *const u32));
        assert!(!writable(ptr));
        assert!(readable_unaligned(ptr as *const u32));
        assert!(writable_unaligned(ptr as *const u32));
    }

    #[kani::proof]
    fn check_slice_too_long() {
        let array: [u16; 2] = kani::any();
        let slice = std::ptr::slice_from_raw_parts(array.as_ptr(), 3);
        assert!(!readable(slice));
    }

    #[kani::proof]
    fn check_str_too_long() {
        let s = "abc";
        let ptr = std::ptr::slice_from_raw_parts(s.as_ptr(), 4) as *const str;
        assert!(!readable(ptr));
    }
}
