// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! This macro generates implementations of the `KaniIntoIter` trait for various common types that are used in `for` loops.
//! We use this trait to overwrite the Rust IntoIter trait to reduce call stacks and avoid complicated loop invariant specifications,
//! while maintaining the semantics of the loop.
use crate::{KaniIntoIter, KaniIter};

/// The iterator of a `for` loop over a `Vec`. It owns the `Vec`, as the `Vec`'s own `into_iter`
/// does: `kani_into_iter` takes the `Vec` by value, so a pointer into its buffer would dangle once
/// the `Vec` is dropped at the end of `kani_into_iter`.
pub struct KaniVecIter<T> {
    pub vec: Vec<T>,
}

impl<T: Clone> KaniIter for KaniVecIter<T> {
    type Item = T;
    fn nth(&self, i: usize) -> Self::Item {
        self.vec[i].clone()
    }
    fn first(&self) -> Self::Item {
        self.nth(0)
    }
    fn assumption(&self) -> bool {
        true
    }
    fn len(&self) -> usize {
        self.vec.len()
    }
}

impl<T: Clone> KaniIntoIter for Vec<T> {
    type Iter = KaniVecIter<T>;
    fn kani_into_iter(self) -> Self::Iter {
        KaniVecIter { vec: self }
    }
}
