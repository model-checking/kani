// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The purpose of this crate is to allow kani to selectively override
//! definitions from the standard library.  Definitions provided below would
//! override the standard library versions.

// See discussion in
// https://rust-lang.zulipchat.com/#narrow/stream/182449-t-compiler.2Fhelp/topic/.E2.9C.94.20Globally.20override.20an.20std.20macro/near/268873354
// for more details.

// re-export all std symbols
pub use std::*;

// The macro overrides below expand to `kani::...` paths in the crates that use them, and the
// `concrete_playback` feature is forwarded to `kani`, so this crate depends on `kani` without
// referring to it. Mark the dependency as used.
use kani as _;

#[cfg(not(feature = "concrete_playback"))]
// Override process calls with stubs.
pub mod process;

// The standard prelude explicitly re-exports the built-in macros
// (rust-lang/rust "Explicitly export core and std macros"), rather than
// injecting them via `#[macro_use] extern crate std`. Because `pub use std::*`
// above also re-exports `std::prelude`, user code would otherwise pick up the
// *original* `println!`/`assert!`/... from the std prelude and ignore the
// overrides defined below. Provide our own `prelude` (which shadows the glob
// re-export) that re-exports Kani's versions of the overridden macros. Explicit
// `use` imports take precedence over the `pub use std::prelude::...::*` globs,
// so only the overridden macros are replaced; everything else comes from std.
#[cfg(not(feature = "concrete_playback"))]
pub mod prelude {
    // The standard prelude is kept free of Kani's `assert`/`debug_assert`/
    // `unreachable`/`panic` overrides: those are core-prelude macros, and putting
    // Kani's versions here makes `#![no_std]` dependencies that import this prelude
    // explicitly (`extern crate std; use std::prelude::v1::*;`, e.g. lazy_static)
    // ambiguous against the injected core prelude (E0659). Instead, kani-compiler
    // injects those overrides only into local crates, not external (registry/git)
    // dependencies (see kani_compiler's macro-override injection). The print family
    // is defined in this
    // crate (std) with no core-prelude counterpart, so overriding it here is safe and
    // applies everywhere (dependencies included), which is important so that a
    // dependency's `println!` does not run real formatting/IO during verification.
    pub mod v1 {
        pub use crate::{eprint, eprintln, print, println};
        pub use std::prelude::v1::*;
    }
    pub mod rust_2015 {
        pub use super::v1::*;
    }
    pub mod rust_2018 {
        pub use super::v1::*;
    }
    pub mod rust_2021 {
        pub use super::v1::*;
        pub use core::prelude::rust_2021::*;
        // Both globs bring `panic` (std's vs core's); prefer std's, matching std's own prelude.
        pub use super::v1::panic;
    }
    pub mod rust_2024 {
        pub use super::v1::panic;
        pub use super::v1::*;
        pub use core::prelude::rust_2024::*;
    }
}

/// This assert macro calls kani's assert function passing it down the condition
/// as well as a message that will be used when reporting the assertion result.
///
/// For the first form that does not involve a message, the macro will generate the following message:
/// assertion failed: cond
/// where `cond` is the stringified condition. For example, for
/// ```rust
/// assert!(1 + 1 == 2);
/// ```
/// the message will be:
/// assertion failed: 1 + 1 == 2
///
/// For the second form that involves a custom message possibly with arguments,
/// the macro will generate a message that is a concat of the custom message
/// along with all the arguments. For example, for
/// ```rust
/// assert!(a + b == c, "The sum of {} and {} is {}", a, b, c);
/// ```
/// the assert message will be:
/// "The sum of {} and {} is {}", a, b, c
#[cfg(not(feature = "concrete_playback"))]
#[macro_export]
macro_rules! assert {
    ($cond:expr $(,)?) => {{
        // Emit a block expression so assert! works in expression positions (#4874).
        // The double negation is to resolve https://github.com/model-checking/kani/issues/2108
        kani::panic_assert(!!$cond, concat!("assertion failed: ", stringify!($cond)));
    }};
    // Before edition 2021, the `assert!` macro could take a single argument
    // that wasn't a string literal. This is not supported in edition 2021 and above.
    // Because we reexport the 2021 edition macro, we need to support this
    // case. For this, if there is a single argument we do the following:
    // If it is a literal: Just pass it through and stringify it.
    // If it isn't a literal: We add a default format
    // specifier to the macro (see https://github.com/model-checking/kani/issues/1375).
    ($cond:expr, $first:literal $(,)?) => {{
        kani::panic_assert(!!$cond, stringify!($first));
        // Process the arguments of the assert inside an unreachable block. This
        // is to make sure errors in the arguments (e.g. an unknown variable or
        // an argument that does not implement the Display or Debug traits) are
        // reported, without creating any overhead on verification performance
        // that may arise from processing strings involved in the arguments.
        // Note that this approach is only correct with the "abort" panic
        // strategy, but is unsound with the "unwind" panic strategy which
        // requires evaluating the arguments (because they might have side
        // effects). This is fine until we add support for the "unwind" panic
        // strategy, which is tracked in
        // https://github.com/model-checking/kani/issues/692
        if false {
            kani::__kani__workaround_core_assert!(true, "{}", $first);
        }
    }};
    ($cond:expr, $first:expr $(,)?) => {{
        kani::panic_assert(!!$cond, stringify!($first));
        // See comment above
        if false {
            kani::__kani__workaround_core_assert!(true, "{}", $first);
        }
    }};
    ($cond:expr, $($arg:tt)+) => {{
        kani::panic_assert(!!$cond, concat!(stringify!($($arg)+)));
        // See comment above
        if false {
            kani::__kani__workaround_core_assert!(true, $($arg)+);
        }
    }};
}

// Override the assert_eq and assert_ne macros to
// 1. Bypass the formatting-related code in the standard library implementation,
//    which is not relevant for verification (see
//    https://github.com/model-checking/kani/issues/14)
// 2. Generate a suitable message for the assert of the form:
//        assertion failed: $left == $right
//    instead of the uninformative:
//        a panicking function core::panicking::assert_failed is invoked
//    (see https://github.com/model-checking/kani/issues/13)
// 3. Call kani::panic_assert so that any instrumentation that it does (e.g. injecting
//    reachability checks) is done for assert_eq and assert_ne, and so that a failure is
//    reported as a panic
#[cfg(not(feature = "concrete_playback"))]
#[macro_export]
macro_rules! assert_eq {
    ($left:expr, $right:expr $(,)?) => ({
        // Add parentheses around the operands to avoid a "comparison operators
        // cannot be chained" error, but exclude the parentheses in the message
        kani::panic_assert(($left) == ($right), concat!("assertion failed: ", stringify!($left == $right)));
    });
    ($left:expr, $right:expr, $($arg:tt)+) => ({
        assert!(($left) == ($right), $($arg)+);
    });
}

#[cfg(not(feature = "concrete_playback"))]
#[macro_export]
macro_rules! assert_ne {
    ($left:expr, $right:expr $(,)?) => ({
        // Add parentheses around the operands to avoid a "comparison operators
        // cannot be chained" error, but exclude the parentheses in the message
        kani::panic_assert(($left) != ($right), concat!("assertion failed: ", stringify!($left != $right)));
    });
    ($left:expr, $right:expr, $($arg:tt)+) => ({
        assert!(($left) != ($right), $($arg)+);
    });
}

// Treat the debug assert macros same as non-debug ones
#[cfg(not(feature = "concrete_playback"))]
#[macro_export]
macro_rules! debug_assert {
    ($($x:tt)*) => ({ if cfg!(debug_assertions) { $crate::assert!($($x)*); } })
}

#[cfg(not(feature = "concrete_playback"))]
#[macro_export]
macro_rules! debug_assert_eq {
    ($($x:tt)*) => ({ if cfg!(debug_assertions) { $crate::assert_eq!($($x)*); } })
}

#[cfg(not(feature = "concrete_playback"))]
#[macro_export]
macro_rules! debug_assert_ne {
    ($($x:tt)*) => ({ if cfg!(debug_assertions) { $crate::assert_ne!($($x)*); } })
}

// Override the print macros to skip all the printing functionality (which is not relevant for
// verification): they evaluate their arguments, but neither format nor print them, so the
// `Display` and `Debug` implementations of the arguments are not checked. With
// `-Z print-formatting` (which sets `--cfg kani_print_formatting`), they run the formatting code
// too, writing into a sink that discards the output.
#[cfg(not(feature = "concrete_playback"))]
#[macro_export]
macro_rules! print {
    ($($x:tt)*) => {{
        #[cfg(kani_print_formatting)]
        $crate::__kani_format_print_args(format_args!($($x)*));
        #[cfg(not(kani_print_formatting))]
        let _ = format_args!($($x)*);
    }};
}

#[cfg(not(feature = "concrete_playback"))]
#[macro_export]
macro_rules! eprint {
    ($($x:tt)*) => {{
        #[cfg(kani_print_formatting)]
        $crate::__kani_format_print_args(format_args!($($x)*));
        #[cfg(not(kani_print_formatting))]
        let _ = format_args!($($x)*);
    }};
}

#[cfg(not(feature = "concrete_playback"))]
#[macro_export]
macro_rules! println {
    () => { $crate::print!("\n") };
    ($($x:tt)*) => {{
        #[cfg(kani_print_formatting)]
        $crate::__kani_format_print_args(format_args!($($x)*));
        #[cfg(not(kani_print_formatting))]
        let _ = format_args!($($x)*);
    }};
}

#[cfg(not(feature = "concrete_playback"))]
#[macro_export]
macro_rules! eprintln {
    () => { $crate::eprint!("\n") };
    ($($x:tt)*) => {{
        #[cfg(kani_print_formatting)]
        $crate::__kani_format_print_args(format_args!($($x)*));
        #[cfg(not(kani_print_formatting))]
        let _ = format_args!($($x)*);
    }};
}

/// The sink into which the print macros format their arguments under `-Z print-formatting`: the
/// output is discarded, only the formatting code runs.
#[cfg(not(feature = "concrete_playback"))]
struct KaniPrintSink;

#[cfg(not(feature = "concrete_playback"))]
impl core::fmt::Write for KaniPrintSink {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        // A real stream reads every byte it is given. Reading the first and the last byte checks
        // that the string lies in one live allocation (a `&str` into freed memory is reported),
        // without a loop. The bytes in between are not read. Reading one arbitrary byte instead
        // would need `kani::any()`, whose value concrete playback would then hand to the next
        // `kani::any()` of the harness, since the real `print!` of the playback test does not
        // consume it. With `-Z uninit-checks`, the formatting code is reported as unsupported
        // before it reaches this sink.
        if let (Some(first), Some(last)) = (s.as_bytes().first(), s.as_bytes().last()) {
            core::hint::black_box((*first, *last));
        }
        Ok(())
    }
}

/// Format `args` as the print macros would, without printing them. Like `std`, panic if a
/// formatting trait implementation returns an error although the sink did not.
#[cfg(not(feature = "concrete_playback"))]
#[doc(hidden)]
pub fn __kani_format_print_args(args: core::fmt::Arguments<'_>) {
    if core::fmt::write(&mut KaniPrintSink, args).is_err() {
        panic!(
            "a formatting trait implementation returned an error when the underlying stream did not"
        );
    }
}

#[cfg(not(feature = "concrete_playback"))]
#[macro_export]
macro_rules! unreachable {
    // The argument, if present, is a literal that represents the error message, i.e.:
    // `unreachable!("Error message")` or `unreachable!()`
    ($($msg:literal)? $(,)?) => (
        kani::panic(concat!("internal error: entered unreachable code: ", $($msg)?))
    );
    // The argument is an expression, such as a variable.
    // ```
    // let msg = format!("Error: {}", code);
    // unreachable!(msg);
    // ```
    // This was supported for 2018 and older rust editions.
    // TODO: Is it possible to trigger an error if 2021 and above?
    // https://github.com/model-checking/kani/issues/1375
    ($($msg:expr)? $(,)?) => (
        kani::panic(concat!("internal error: entered unreachable code: ", stringify!($($msg)?)))
    );
    // The first argument is the format and the rest contains tokens to be included in the msg.
    // `unreachable!("Error: {}", code);`
    // We have the same issue as with panic!() described bellow where we over-approx what we can
    // handle.
    ($fmt:expr, $($arg:tt)*) => {{
        if false {
            kani::__kani__workaround_core_assert!(true, $fmt, $($arg)+);
        }
        kani::panic(concat!("internal error: entered unreachable code: ",
        stringify!($fmt, $($arg)*)))}};
}

#[cfg(not(feature = "concrete_playback"))]
#[macro_export]
macro_rules! panic {
    // No argument is given.
    () => (
        kani::panic("explicit panic")
    );
    // The argument is a literal that represents the error message, i.e.:
    // `panic!("Error message")`
    ($msg:literal $(,)?) => ({
        if false {
            kani::__kani__workaround_core_assert!(true, $msg);
        }
        kani::panic(concat!($msg))
    });
    // The argument is an expression, such as a variable.
    // ```
    // let msg = format!("Error: {}", code);
    // panic!(msg);
    // ```
    // This was supported for 2018 and older rust editions.
    // TODO: Is it possible to trigger an error if 2021 and above?
    // https://github.com/model-checking/kani/issues/1375
    ($msg:expr $(,)?) => ({
        kani::panic(stringify!($msg));
    });
    // All other cases, e.g.:
    // `panic!("Error: {}", code);`
    ($($arg:tt)+) => {{
        if false {
            kani::__kani__workaround_core_assert!(true, $($arg)+);
        }
        kani::panic(stringify!($($arg)+));
    }};
}
