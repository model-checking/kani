// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The reproducer of https://github.com/model-checking/kani/issues/4842.

#[allow(unused)]
async fn foo<'a>() {
    let _data = &mut [0u8; { !0usize / 8 }];
    bar().await
}

async fn bar() {}

fn main() {}
