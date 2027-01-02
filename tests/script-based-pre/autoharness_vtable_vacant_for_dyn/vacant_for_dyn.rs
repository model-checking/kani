// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The reproducer of https://github.com/model-checking/kani/issues/5431.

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
    fn f(&self) {}
}
impl TechnicallyDynCompatible for () {}
fn technically_dyn_compatible_is_dyn_compatible() {
    let x: &TechnicallyDynCompatible = &();
}
