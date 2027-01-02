// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Check that a method of `dyn Trait` can be coerced to a function pointer, and that calling the
//! pointer dispatches on the concrete type behind the trait object.
//! <https://github.com/model-checking/kani/issues/5412>

trait Shape {
    fn area(&self) -> u32;
    fn grow(&mut self, by: u8);
}

struct Square(u8);
struct Strip(u8);

impl Shape for Square {
    fn area(&self) -> u32 {
        self.0 as u32 * self.0 as u32
    }

    fn grow(&mut self, by: u8) {
        self.0 = self.0.saturating_add(by);
    }
}

impl Shape for Strip {
    fn area(&self) -> u32 {
        self.0 as u32
    }

    fn grow(&mut self, _by: u8) {}
}

#[kani::proof]
fn check_shared_receiver() {
    let area: fn(&(dyn Shape + 'static)) -> u32 = <dyn Shape as Shape>::area;
    let side: u8 = kani::any();
    assert_eq!(area(&Square(side)), side as u32 * side as u32);
    assert_eq!(area(&Strip(side)), side as u32);
}

#[kani::proof]
fn check_mutable_receiver() {
    let grow: fn(&mut (dyn Shape + 'static), u8) = <dyn Shape as Shape>::grow;
    let side: u8 = kani::any();
    let by: u8 = kani::any();
    let mut square = Square(side);
    let mut strip = Strip(side);
    grow(&mut square, by);
    grow(&mut strip, by);
    assert_eq!(square.0, side.saturating_add(by));
    assert_eq!(strip.0, side);
}
