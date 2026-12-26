// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! This macro generates implementations of the `KaniIntoIter` trait for various common types that are used in `for` loops.
//! We use this trait to overwrite the Rust IntoIter trait to reduce call stacks and avoid complicated loop invariant specifications,
//! while maintaining the semantics of the loop.
use crate::{KaniIntoIter, KaniIter, KaniPtrIter};

/// Moves the items out of a `Vec`, so that each item is dropped when the loop body is done with it.
/// The buffer of the vector stays allocated until the end of the loop.
///
/// Two differences from Rust remain:
/// - Items that are left after a `break` are leaked instead of dropped.
/// - `first` returns a clone, which is dropped too, because the loop calls `nth(0)` after it.
pub struct KaniVecIter<T> {
    iter: KaniPtrIter<T>,
    /// Has length 0, so that dropping it frees the buffer but doesn't drop the items again.
    _buffer: Vec<T>,
}

impl<T: Clone> KaniIter for KaniVecIter<T> {
    type Item = T;
    /// Call this at most once for each index, since it moves the item.
    fn nth(&self, i: usize) -> Self::Item {
        unsafe { self.iter.ptr.wrapping_add(i).read() }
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
    fn kani_into_iter(mut self) -> Self::Iter {
        let iter = KaniPtrIter::new(self.as_ptr(), self.len());
        unsafe { self.set_len(0) };
        KaniVecIter { iter, _buffer: self }
    }
}
