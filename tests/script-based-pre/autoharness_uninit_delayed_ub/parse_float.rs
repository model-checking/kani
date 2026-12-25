// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The reproducer of https://github.com/model-checking/kani/issues/4852.

fn main() {
    if let Ok(x) = "".parse() {
        assert_eq!(8.1415, x)
    }
}
