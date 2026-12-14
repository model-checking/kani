// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks

//! `let _ = *p;` reads the pointer `p`, but no value of the type it points to, so the byte 2 behind
//! a `*const bool` is not checked. Miri accepts this harness.

#[kani::proof]
fn place_mention_of_invalid_pointee() {
    let byte = 2u8;
    let p = (&raw const byte).cast::<bool>();
    unsafe {
        let _ = *p;
    }
}
