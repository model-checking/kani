// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks
// kani-verify-fail
//! Moving the contents out of a `Box` that is a field of a packed struct: the drop glue then frees
//! the `Box` shell through a `&mut Box` to the field, which is misaligned
//! (<https://github.com/rust-lang/rust/issues/164561>). The reference is made by the compiler and
//! only passed on, so the harness is UB.
//! FIXME: Kani verifies it: <https://github.com/model-checking/kani/issues/5307>.

/// A type with drop glue: moving it out of the `Box` leaves a `Box` shell that the drop glue frees.
struct WithDrop(u32);

impl Drop for WithDrop {
    fn drop(&mut self) {}
}

#[repr(C, packed)]
struct Packed(u8, Box<WithDrop>);

/// Aligned to 8, so that the `Box` at offset 1 of `Packed` is misaligned wherever it is placed.
#[repr(C, align(8))]
struct Holder {
    p: Packed,
}

#[inline(never)]
fn take_contents(h: Holder) -> u32 {
    let contents = *h.p.1;
    contents.0
}

#[kani::proof]
fn move_out_of_box_in_packed_field() {
    let v = take_contents(Holder { p: Packed(0, Box::new(WithDrop(7))) });
    assert_eq!(v, 7);
}
