// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z uninit-checks

//! Regression for #5457. The only path to FOO in the harness is through BAR's initializer.

static FOO: i32 = 42;
struct Foo(*const i32);
unsafe impl Sync for Foo {}
static BAR: Foo = Foo(&FOO as *const i32);

#[kani::proof]
fn static_ptr_field_read() {
    unsafe {
        assert!(*BAR.0 == 42);
    }
}
