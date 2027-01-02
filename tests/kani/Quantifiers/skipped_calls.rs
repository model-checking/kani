// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z quantifiers --only-codegen

// Each level calls the previous one twice. Scanning every path through the
// non-returning helper would visit the leaf over a million times.
macro_rules! shared_calls {
    ($name:ident, $next:ident $(, $rest:ident)*) => {
        #[inline(never)]
        fn $name(i: usize) -> usize {
            $next($next(i))
        }
        shared_calls!($next $(, $rest)*);
    };
    ($leaf:ident) => {
        #[inline(never)]
        fn $leaf(i: usize) -> usize {
            i / 2
        }
    };
}

shared_calls!(
    f20, f19, f18, f17, f16, f15, f14, f13, f12, f11, f10, f9, f8, f7, f6, f5, f4, f3, f2, f1, f0
);

#[inline(never)]
fn stop(i: usize) -> ! {
    assert_eq!(f20(i), 0);
    panic!("stop")
}

#[inline(never)]
fn checked(i: usize) -> bool {
    if i > 1 {
        stop(i);
    }
    true
}

#[kani::proof]
fn shared_descendants() {
    assert!(kani::forall!(|i in (0, 2)| checked(i)));
}
