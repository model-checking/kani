// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! This macro generates implementations of the `KaniIntoIter` trait for various common types that are used in `for` loops.
//! We use this trait to overwrite the Rust IntoIter trait to reduce call stacks and avoid complicated loop invariant specifications,
//! while maintaining the semantics of the loop.
use crate::{KaniIntoIter, KaniIter, KaniPtrIter};

/// Iterates over the items of a `Vec` and owns it, so that the items stay allocated until the end of
/// the loop.
pub struct KaniVecIter<T> {
    iter: KaniPtrIter<T>,
    _vec: Vec<T>,
}

impl<T: Clone> KaniIter for KaniVecIter<T> {
    type Item = T;
    fn nth(&self, i: usize) -> Self::Item {
        self.iter.nth(i)
    }
    fn first(&self) -> Self::Item {
        self.iter.first()
    }
    fn len(&self) -> usize {
        self.iter.len()
    }
}

impl<T: Clone> KaniIntoIter for Vec<T> {
    type Iter = KaniVecIter<T>;
    fn kani_into_iter(self) -> Self::Iter {
        KaniVecIter { iter: KaniPtrIter::new(self.as_ptr(), self.len()), _vec: self }
    }
}
