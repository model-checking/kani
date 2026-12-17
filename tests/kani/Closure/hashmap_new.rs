// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Check that Kani compiles code that reaches `HashMap::new` and `HashSet::new`
//! (<https://github.com/model-checking/kani/issues/5101>). `RandomState::new` reads a
//! `thread_local!` key, and `std` defines the closures that initialize that key inside an inline
//! constant. Kani used to look up the attributes of that constant, which rustc does not store in
//! crate metadata, and panic.
//!
//! The harnesses only take the address of each constructor, which makes Kani compile it. A call
//! would also reach the operating system's source of random keys, which Kani does not support.

use std::collections::{HashMap, HashSet};
use std::hash::RandomState;

#[kani::proof]
fn hashmap_new() {
    let new: fn() -> HashMap<u8, u8> = HashMap::new;
    std::hint::black_box(new);
}

#[kani::proof]
fn hashset_new() {
    let new: fn() -> HashSet<u8> = HashSet::new;
    std::hint::black_box(new);
}

#[kani::proof]
fn random_state_new() {
    let new: fn() -> RandomState = RandomState::new;
    std::hint::black_box(new);
}
