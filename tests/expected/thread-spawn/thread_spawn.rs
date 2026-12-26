// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Kani does not model threads, and spawning one runs `std`'s own implementation, which reaches
//! unsupported foreign functions. Before reaching them, CBMC did not terminate in minutes even
//! for `thread::spawn(|| {}).join()`: https://github.com/model-checking/kani/issues/2684
//!
//! Spawning a thread is now reported as unsupported at the spawn, so these harnesses fail
//! quickly, and only if the spawn is reachable.

use std::thread;

/// The reproducer of #2684.
#[kani::proof]
fn check_spawn_join() {
    thread::spawn(|| {}).join().unwrap()
}

#[kani::proof]
fn check_builder_spawn() {
    let handle = thread::Builder::new().name("worker".into()).spawn(|| 1).unwrap();
    assert_eq!(handle.join().unwrap(), 1);
}

/// A spawn that is not reachable does not make verification fail.
#[kani::proof]
fn check_unreachable_spawn() {
    let spawn: bool = kani::any();
    kani::assume(!spawn);
    if spawn {
        thread::spawn(|| {}).join().unwrap();
    }
}
