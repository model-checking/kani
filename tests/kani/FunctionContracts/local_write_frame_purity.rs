// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts
//! Regression tests for empty-`modifies` frame-purity analysis (issue #5444).
//!
//! Functions under `proof_for_contract` with no `#[kani::modifies(...)]` clauses that write
//! through `&mut` or raw pointers to their own stack locals (including via helper methods,
//! raw pointer offsets, and local `Drop` implementations) should verify cleanly without
//! triggering redundant DFCC write-set bit-blasting, while still checking all preconditions
//! and postconditions.

extern crate kani;

const NPC: u64 = 36_525 * 86_400 * 1_000_000_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug, kani::Arbitrary)]
pub struct Duration {
    c: i16,
    n: u64,
}

const MAX: Duration = Duration { c: i16::MAX, n: NPC };
const MIN: Duration = Duration { c: i16::MIN, n: 0 };

impl Duration {
    const fn norm(&self) -> bool {
        self.n < NPC || (self.c == i16::MAX && self.n == NPC)
    }

    fn normalize(&mut self) {
        if self.n >= NPC && self.c != i16::MAX {
            self.c += 1;
            self.n -= NPC;
        }
    }
}

const fn canon(c: i32, n: i128) -> Duration {
    let k = NPC as i128;
    let (c, r) = if n >= k { (c as i64 + 1, n - k) } else { (c as i64, n) };
    if c >= 32768 {
        MAX
    } else if c < -32768 {
        MIN
    } else {
        Duration { c: c as i16, n: r as u64 }
    }
}

#[kani::requires(a.norm() && b.norm())]
#[kani::ensures(|r: &Duration| *r == canon(a.c as i32 + b.c as i32, a.n as i128 + b.n as i128))]
pub fn add(mut a: Duration, mut b: Duration) -> Duration {
    a.normalize();
    b.normalize();
    let mut c = i32::from(a.c) + i32::from(b.c);
    let mut n = a.n + b.n;
    if n >= NPC {
        c += 1;
        n -= NPC;
    }
    if c > i32::from(i16::MAX) {
        MAX
    } else if c < i32::from(i16::MIN) {
        MIN
    } else {
        Duration { c: c as i16, n }
    }
}

fn any_norm() -> Duration {
    let d: Duration = kani::any();
    kani::assume(d.norm());
    d
}

#[kani::proof_for_contract(add)]
fn check_add_local_mut_methods() {
    let _ = add(any_norm(), any_norm());
}

/// A helper writing through a raw pointer passed from a caller's stack local.
unsafe fn bump_through_raw(p: *mut u32, delta: u32) {
    unsafe {
        *p = (*p).wrapping_add(delta);
    }
}

/// A frame-local struct with a `Drop` implementation that only writes its own field.
struct LocalCounter {
    acc: u32,
}

impl Drop for LocalCounter {
    fn drop(&mut self) {
        self.acc = self.acc.wrapping_add(1);
    }
}

#[kani::ensures(|r: &u32| *r == x.wrapping_add(2))]
fn local_raw_ptr_and_drop(x: u32) -> u32 {
    let mut acc = x;
    let p: *mut u32 = &mut acc as *mut u32;
    unsafe {
        bump_through_raw(p, 1);
        *p = (*p).wrapping_add(1);
    }
    let _guard = LocalCounter { acc };
    acc
}

#[kani::proof_for_contract(local_raw_ptr_and_drop)]
fn check_local_raw_ptr_and_drop() {
    let _ = local_raw_ptr_and_drop(kani::any());
}
