// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The reproducer of https://github.com/model-checking/kani/issues/4851.

#![allow(non_camel_case_types)]

struct cat;
impl cat {
    fn play(self) {}
}
