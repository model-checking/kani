// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The reproducer of https://github.com/model-checking/kani/issues/4840.

fn main() {
    let x = [0usize; 0xffff_ffff_ffff_ffff];
}
