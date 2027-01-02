// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! A trait object of a trait whose where clause holds for the concrete type but not for the
//! trait object type used to crash the compiler while building the vtable:
//! https://github.com/model-checking/kani/issues/5431
//!
//! For `dyn TechnicallyDynCompatible`, `(): HasAssoc<Assoc = Self>` does not hold, so the vtable
//! type has no slot for `f`, while the vtable entries for `()` do. `f` cannot be called through the
//! trait object, so the vtable leaves it out too.

trait HasAssoc {
    type Assoc;
}
impl HasAssoc for () {
    type Assoc = ();
}
trait TechnicallyDynCompatible
where
    (): HasAssoc<Assoc = Self>,
{
    fn f(&self) -> u8 {
        1
    }
}
impl TechnicallyDynCompatible for () {}

#[kani::proof]
fn check_trait_object() {
    let x: &dyn TechnicallyDynCompatible = &();
    assert_eq!(std::mem::size_of_val(x), 0);
    assert_eq!(std::mem::align_of_val(x), 1);
    let boxed: Box<dyn TechnicallyDynCompatible> = Box::new(());
    drop(boxed);
    assert_eq!(().f(), 1);
}

/// The trait object points to a `()`, so this assertion must fail.
#[kani::proof]
fn check_trait_object_size_wrong() {
    let x: &dyn TechnicallyDynCompatible = &();
    assert_eq!(std::mem::size_of_val(x), 1);
}
