// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
//! This crate is a macro_only crate. It is designed to be used in `no_core` and `no_std`
//! environment.
//!
//! It will contain macros that generate core components of Kani.
//!
//! For regular usage, the kani library will invoke these macros to generate its components as if
//! they were declared in that library.
//!
//! For `no_core` and `no_std` crates, they will have to directly invoke those macros inside a
//! `kani` module in order to generate all the required components.
//! I.e., the components will be part of the crate being compiled.
//!
//! Note that any crate level attribute should be added by kani_driver as RUSTC_FLAGS.
//! E.g.: `register_tool(kanitool)`

#![feature(no_core)]
#![no_core]

mod arbitrary;
mod bounded_arbitrary;
mod float;
mod invariant;
mod iter;
mod mem;
mod mem_init;
mod models;
mod valid_value;

pub use kani_macros::*;

/// Users should only need to invoke this.
///
/// Options are:
/// - `kani`: Add definitions needed for Kani library.
/// - `core`: Define a `kani` module inside `core` crate.
/// - `std`: TODO: Define a `kani` module inside `std` crate. Users must define kani inside core.
#[macro_export]
macro_rules! kani_lib {
    (core) => {
        #[cfg(kani)]
        #[unstable(feature = "kani", issue = "none")]
        pub mod kani {
            // We need to list them all today because there is conflict with unstable.
            use core as core_path;
            pub use kani_core::*;

            kani_core::kani_intrinsics!();
            kani_core::generate_arbitrary!();
            kani_core::generate_bounded_arbitrary!();
            kani_core::generate_invariant!();
            kani_core::generate_models!();
            kani_core::generate_iter!();

            pub mod float {
                kani_core::generate_float!(core);
            }

            pub mod mem {
                kani_core::kani_mem!(core);
            }

            mod mem_init {
                kani_core::kani_mem_init!(core);
            }

            mod valid_value {
                kani_core::kani_valid_value!(core);
            }
        }
    };

    (kani) => {
        pub use kani_core::*;
        use std as core_path;

        kani_core::kani_intrinsics!();
        kani_core::generate_arbitrary!();
        kani_core::generate_bounded_arbitrary!();
        kani_core::generate_invariant!();
        kani_core::generate_models!();
        kani_core::generate_iter!();

        pub mod float {
            //! This module contains functions useful for float-related checks
            kani_core::generate_float!(std);
        }

        pub mod mem {
            //! This module contains functions useful for checking unsafe memory access.
            //!
            //! Given the following validity rules provided in the Rust documentation:
            //! <https://doc.rust-lang.org/std/ptr/index.html> (accessed May 20th, 2025)
            //!
            //! 1. For memory accesses of size zero, every pointer is valid, including the null pointer.
            //!    The following points are only concerned with non-zero-sized accesses.
            //! 2. A null pointer is never valid.
            //! 3. For a pointer to be valid, it is necessary, but not always sufficient, that the pointer
            //!    be dereferenceable: the memory range of the given size starting at the pointer must all be
            //!    within the bounds of a single allocated object. Note that in Rust, every (stack-allocated)
            //!    variable is considered a separate allocated object.
            //! 4. All accesses performed by functions in this module are non-atomic in the sense of atomic
            //!    operations used to synchronize between threads.
            //!    This means it is undefined behavior to perform two concurrent accesses to the same location
            //!    from different threads unless both accesses only read from memory.
            //!    Notice that this explicitly includes `read_volatile` and `write_volatile`:
            //!    Volatile accesses cannot be used for inter-thread synchronization.
            //! 5. The result of casting a reference to a pointer is valid for as long as the underlying
            //!    object is live and no reference (just raw pointers) is used to access the same memory.
            //!    That is, reference and pointer accesses cannot be interleaved.
            //!
            //! Kani is able to verify #1, #2, and #3 today.
            //!
            //! The functions here accept pointers to any `T: PointeeSized`. For a type with no known
            //! size or alignment, such as an `extern type`, the predicates that depend on them return
            //! `false`, and `checked_size_of_raw` and `checked_align_of_raw` return `None`. Under
            //! concrete playback these run as ordinary Rust, which can only compute the size of a
            //! value whose size is known at run time, so there `T` must be `MetaSized`: code that
            //! relies on the looser bound does not build for concrete playback. `same_allocation`
            //! does not depend on size and accepts any `T: PointeeSized` in both modes.
            kani_core::kani_mem!(std);
        }

        mod mem_init {
            //! This module provides instrumentation for tracking memory initialization of raw pointers.
            //!
            //! Currently, memory initialization is tracked on per-byte basis, so each byte of memory pointed to
            //! by raw pointers could be either initialized or uninitialized. Padding bytes are always
            //! considered uninitialized when read as data bytes. Each type has a type layout to specify which
            //! bytes are considered to be data and which -- padding. This is determined at compile time and
            //! statically injected into the program (see `Layout`).
            //!
            //! Compiler automatically inserts calls to `is_xxx_initialized` and `set_xxx_initialized` at
            //! appropriate locations to get or set the initialization status of the memory pointed to.
            //!
            //! Note that for each harness, tracked object and tracked offset are chosen non-deterministically,
            //! so calls to `is_xxx_initialized` should be only used in assertion contexts.
            kani_core::kani_mem_init!(std);
        }

        mod valid_value {
            //! State for `-Z valid-value-checks`: whether the bytes a typed read covers may have
            //! been written without a type check, as `write_bytes` and copies write them. Like
            //! memory initialization, it is tracked for one byte chosen nondeterministically per
            //! harness, so a read of an invalid value at any byte is found by the execution that
            //! tracks that byte.
            kani_core::kani_valid_value!(std);
        }
    };
}

/// Kani intrinsics contains the public APIs used by users to verify their harnesses.
/// This macro is a part of kani_core as that allows us to verify even libraries that are no_core
/// such as core in rust's std library itself.
///
/// TODO: Use this inside kani library so that we dont have to maintain two copies of the same intrinsics.
#[allow(clippy::crate_in_macro_def)]
#[macro_export]
macro_rules! kani_intrinsics {
    () => {
        /// Creates an assumption that will be valid after this statement run. Note that the assumption
        /// will only be applied for paths that follow the assumption. If the assumption doesn't hold, the
        /// program will exit successfully.
        ///
        /// # Example:
        ///
        /// The code snippet below should never panic.
        ///
        /// ```no_run
        /// let i : i32 = kani::any();
        /// kani::assume(i > 10);
        /// if i < 0 {
        ///   panic!("This will never panic");
        /// }
        /// ```
        ///
        /// The following code may panic though:
        ///
        /// ```no_run
        /// let i : i32 = kani::any();
        /// assert!(i < 0, "This may panic and verification should fail.");
        /// kani::assume(i > 10);
        /// ```
        #[inline(never)]
        #[kanitool::fn_marker = "AssumeHook"]
        #[cfg(not(feature = "concrete_playback"))]
        pub fn assume(cond: bool) {
            let _ = cond;
        }

        #[inline(never)]
        #[kanitool::fn_marker = "AssumeHook"]
        #[cfg(feature = "concrete_playback")]
        pub fn assume(cond: bool) {
            assert!(cond, "`kani::assume` should always hold");
        }

        /// Creates an assertion of the specified condition and message.
        ///
        /// # Example:
        ///
        /// ```no_run
        /// let x: bool = kani::any();
        /// let y = !x;
        /// kani::assert(x || y, "ORing a boolean variable with its negation must be true")
        /// ```
        #[cfg(not(feature = "concrete_playback"))]
        #[inline(never)]
        #[kanitool::fn_marker = "AssertHook"]
        pub const fn assert(cond: bool, msg: &'static str) {
            let _ = cond;
            let _ = msg;
        }

        #[cfg(feature = "concrete_playback")]
        #[inline(never)]
        #[kanitool::fn_marker = "AssertHook"]
        pub const fn assert(cond: bool, msg: &'static str) {
            assert!(cond, "{}", msg);
        }

        #[macro_export]
        macro_rules! forall {
            // Typed variable: |d: u64 in (lo, hi)| predicate
            // Uses $t:tt instead of $t:ty because Rust macro rules do not allow
            // `ty` fragments to be followed by `in`. This means the type must be
            // a single token (e.g., u64, usize, i32) — path types like
            // std::num::NonZeroU64 are not supported in this position.
            (|$i:ident : $t:tt in ($lower_bound:expr, $upper_bound:expr)| $predicate:expr) => {{
                let lower_bound: $t = $lower_bound;
                let upper_bound: $t = $upper_bound;
                let predicate = |$i: $t| $predicate;
                kani::internal::kani_forall(lower_bound, upper_bound, predicate)
            }};
            (|$i:ident in ($lower_bound:expr, $upper_bound:expr)| $predicate:expr) => {{
                let lower_bound: usize = $lower_bound;
                let upper_bound: usize = $upper_bound;
                let predicate = |$i| $predicate;
                kani::internal::kani_forall(lower_bound, upper_bound, predicate)
            }};
            (|$i:ident | $predicate:expr) => {{
                let predicate = |$i| $predicate;
                kani::internal::kani_forall(usize::MIN, usize::MAX, predicate)
            }};
        }

        #[macro_export]
        macro_rules! exists {
            (|$i:ident : $t:tt in ($lower_bound:expr, $upper_bound:expr)| $predicate:expr) => {{
                let lower_bound: $t = $lower_bound;
                let upper_bound: $t = $upper_bound;
                let predicate = |$i: $t| $predicate;
                kani::internal::kani_exists(lower_bound, upper_bound, predicate)
            }};
            (|$i:ident in ($lower_bound:expr, $upper_bound:expr)| $predicate:expr) => {{
                let lower_bound: usize = $lower_bound;
                let upper_bound: usize = $upper_bound;
                let predicate = |$i| $predicate;
                kani::internal::kani_exists(lower_bound, upper_bound, predicate)
            }};
            (|$i:ident | $predicate:expr) => {{
                let predicate = |$i| $predicate;
                kani::internal::kani_exists(usize::MIN, usize::MAX, predicate)
            }};
        }

        /// Creates a cover property with the specified condition and message.
        ///
        /// # Example:
        ///
        /// ```no_run
        /// # use crate::kani;
        /// #
        /// # let array: [u8; 10]  = kani::any();
        /// # let slice = kani::slice::any_slice_of_array(&array);
        /// kani::cover(slice.len() == 0, "The slice may have a length of 0");
        /// ```
        ///
        /// A cover property checks if there is at least one execution that satisfies
        /// the specified condition at the location in which the function is called.
        ///
        /// Cover properties are reported as:
        ///  - SATISFIED: if Kani found an execution that satisfies the condition
        ///  - UNSATISFIABLE: if Kani proved that the condition cannot be satisfied
        ///  - UNREACHABLE: if Kani proved that the cover property itself is unreachable (i.e. it is vacuously UNSATISFIABLE)
        ///
        /// This function is called by the [`cover!`] macro. The macro is more
        /// convenient to use.
        ///
        #[inline(never)]
        #[kanitool::fn_marker = "CoverHook"]
        pub const fn cover(_cond: bool, _msg: &'static str) {}

        /// A cover of one of Kani's own vacuity checks: the cover that an automatic harness
        /// reaches before it calls the function under test, and the two covers of a contract
        /// check (see `internal::contract_check_mode` and
        /// `internal::contract_precondition_holds`).
        ///
        /// Kani generates it like [`cover`], but with a location that has no file. The location
        /// of an ordinary user cover has one, so kani-driver can tell these covers from a user
        /// cover with the same text. Kani ignores the marker of this hook on a function of
        /// another crate, and reports a compile error for a second function with it in the crate
        /// of the Kani library (`core`, when Kani verifies the standard library).
        ///
        /// This is not a defense against deliberate misuse. A dependency compiled with
        /// `--remap-path-prefix` that maps its source file to an empty path has covers without a
        /// file. A harness that calls the `#[doc(hidden)]` functions
        /// `internal::contract_check_mode` or `internal::contract_precondition_holds` itself
        /// reaches their covers. And when Kani verifies the standard library, this function is in
        /// `core`, so a harness in `core` can call it. Each of these can defeat the vacuity check
        /// of a harness.
        #[inline(never)]
        #[allow(dead_code)]
        #[kanitool::fn_marker = "InternalCoverHook"]
        pub(crate) const fn internal_cover(_cond: bool, _msg: &'static str) {}

        /// This creates an symbolic *valid* value of type `T`. You can assign the return value of this
        /// function to a variable that you want to make symbolic.
        ///
        /// # Example:
        ///
        /// In the snippet below, we are verifying the behavior of the function `fn_under_verification`
        /// under all possible `NonZeroU8` input values, i.e., all possible `u8` values except zero.
        ///
        /// ```no_run
        /// # use std::num::NonZeroU8;
        /// # use crate::kani;
        /// #
        /// # fn fn_under_verification(_: NonZeroU8) {}
        /// let inputA = kani::any::<core::num::NonZeroU8>();
        /// fn_under_verification(inputA);
        /// ```
        ///
        /// Note: This is a safe construct and can only be used with types that implement the `Arbitrary`
        /// trait. The Arbitrary trait is used to build a symbolic value that represents all possible
        /// valid values for type `T`.
        #[kanitool::fn_marker = "AnyModel"]
        #[inline(always)]
        pub fn any<T: Arbitrary>() -> T {
            T::any()
        }

        /// A [`core::fmt::Write`] sink that discards everything written to it, used by the
        /// `check_*_fmt` and `any_formatter` models below. Writing never fails, so `fmt`
        /// implementations are not verified against the write-error path.
        #[doc(hidden)]
        pub struct DiscardingSink;

        impl core_path::fmt::Write for DiscardingSink {
            fn write_str(&mut self, _s: &str) -> core_path::fmt::Result {
                Ok(())
            }
        }

        /// Exercise a type's `Debug` implementation by formatting a value into a sink that
        /// discards the output. The `Formatter` is constructed by the core formatting
        /// machinery, so it is always valid; panics or undefined behavior inside the `fmt`
        /// implementation are detected as usual. Note that the `Formatter` carries the default
        /// formatting parameters, i.e. paths that `fmt` takes only for a non-default width,
        /// precision, fill, alignment, sign, or the alternate (`{:#?}`) flag are not covered.
        ///
        /// This model is used by the compiler to generate automatic harnesses for `Debug::fmt`
        /// implementations (`kani autoharness`), whose `&mut Formatter` argument cannot be
        /// generated nondeterministically.
        #[kanitool::fn_marker = "CheckDebugFmtModel"]
        #[inline(never)]
        #[doc(hidden)]
        pub fn check_debug_fmt<T: core_path::fmt::Debug>(value: &T) {
            let _ = core_path::fmt::write(&mut DiscardingSink, format_args!("{value:?}"));
        }

        /// Like [check_debug_fmt], but for `Display` implementations.
        #[kanitool::fn_marker = "CheckDisplayFmtModel"]
        #[inline(never)]
        #[doc(hidden)]
        pub fn check_display_fmt<T: core_path::fmt::Display>(value: &T) {
            let _ = core_path::fmt::write(&mut DiscardingSink, format_args!("{value}"));
        }

        /// Like [check_debug_fmt], but for `Binary` implementations.
        #[kanitool::fn_marker = "CheckBinaryFmtModel"]
        #[inline(never)]
        #[doc(hidden)]
        pub fn check_binary_fmt<T: core_path::fmt::Binary>(value: &T) {
            let _ = core_path::fmt::write(&mut DiscardingSink, format_args!("{value:b}"));
        }

        /// Like [check_debug_fmt], but for `Octal` implementations.
        #[kanitool::fn_marker = "CheckOctalFmtModel"]
        #[inline(never)]
        #[doc(hidden)]
        pub fn check_octal_fmt<T: core_path::fmt::Octal>(value: &T) {
            let _ = core_path::fmt::write(&mut DiscardingSink, format_args!("{value:o}"));
        }

        /// Like [check_debug_fmt], but for `LowerHex` implementations.
        #[kanitool::fn_marker = "CheckLowerHexFmtModel"]
        #[inline(never)]
        #[doc(hidden)]
        pub fn check_lower_hex_fmt<T: core_path::fmt::LowerHex>(value: &T) {
            let _ = core_path::fmt::write(&mut DiscardingSink, format_args!("{value:x}"));
        }

        /// Like [check_debug_fmt], but for `UpperHex` implementations.
        #[kanitool::fn_marker = "CheckUpperHexFmtModel"]
        #[inline(never)]
        #[doc(hidden)]
        pub fn check_upper_hex_fmt<T: core_path::fmt::UpperHex>(value: &T) {
            let _ = core_path::fmt::write(&mut DiscardingSink, format_args!("{value:X}"));
        }

        /// Like [check_debug_fmt], but for `LowerExp` implementations.
        #[kanitool::fn_marker = "CheckLowerExpFmtModel"]
        #[inline(never)]
        #[doc(hidden)]
        pub fn check_lower_exp_fmt<T: core_path::fmt::LowerExp>(value: &T) {
            let _ = core_path::fmt::write(&mut DiscardingSink, format_args!("{value:e}"));
        }

        /// Like [check_debug_fmt], but for `UpperExp` implementations.
        #[kanitool::fn_marker = "CheckUpperExpFmtModel"]
        #[inline(never)]
        #[doc(hidden)]
        pub fn check_upper_exp_fmt<T: core_path::fmt::UpperExp>(value: &T) {
            let _ = core_path::fmt::write(&mut DiscardingSink, format_args!("{value:E}"));
        }

        /// Like [check_debug_fmt], but for `Pointer` implementations.
        ///
        /// Unlike the other formatting traits, `Pointer` for `&T` formats the address of the
        /// reference rather than delegating to `T`, so `{value:p}` would never reach `T`'s
        /// implementation. `ViaPointer` calls it directly.
        #[kanitool::fn_marker = "CheckPointerFmtModel"]
        #[inline(never)]
        #[doc(hidden)]
        pub fn check_pointer_fmt<T: core_path::fmt::Pointer>(value: &T) {
            struct ViaPointer<'a, T: ?Sized>(&'a T);
            impl<T: ?Sized + core_path::fmt::Pointer> core_path::fmt::Pointer for ViaPointer<'_, T> {
                fn fmt(&self, f: &mut core_path::fmt::Formatter<'_>) -> core_path::fmt::Result {
                    core_path::fmt::Pointer::fmt(self.0, f)
                }
            }
            let via = ViaPointer(value);
            let _ = core_path::fmt::write(&mut DiscardingSink, format_args!("{via:p}"));
        }

        /// Generate a `Formatter` over a sink that discards its output, with every formatting
        /// option nondeterministic: width and precision (each unset or up to `N`, at most
        /// `u16::MAX`), fill
        /// character, alignment, sign, the alternate and zero-padding flags, and debug hex mode.
        /// Every combination is a valid `Formatter`, so none is excluded. The sink never
        /// fails, so paths that handle a write error are not reached.
        ///
        /// This model is used by the compiler to generate `&Formatter` and `&mut Formatter`
        /// arguments for automatic harnesses (`kani autoharness`). Note that any verification
        /// result obtained with a bounded value like this one is valid only up to the bound.
        #[kanitool::fn_marker = "AnyFormatterModel"]
        #[inline(never)]
        #[doc(hidden)]
        pub fn any_formatter<const N: usize>(
            sink: &mut DiscardingSink,
        ) -> core_path::fmt::Formatter<'_> {
            use core_path::fmt::{Alignment, DebugAsHex, FormattingOptions, Sign};
            // Width and precision: unset, or a count in `0..=N` (capped at `u16::MAX`, their type in
            // the API), by reduction rather than by an assumption. Written out rather than as a nested
            // fn, which the standard-library flow would offer a harness of its own.
            let max = N.min(u16::MAX as usize);
            let width = match <Option<u16> as Arbitrary>::any() {
                None => None,
                Some(v) => Some((v as usize % (max + 1)) as u16),
            };
            let precision = match <Option<u16> as Arbitrary>::any() {
                None => None,
                Some(v) => Some((v as usize % (max + 1)) as u16),
            };
            let mut options = FormattingOptions::new();
            options
                .width(width)
                .precision(precision)
                .fill(<char as Arbitrary>::any())
                .alternate(<bool as Arbitrary>::any())
                .sign_aware_zero_pad(<bool as Arbitrary>::any())
                .align(match <Option<u8> as Arbitrary>::any() {
                    None => None,
                    Some(0) => Some(Alignment::Left),
                    Some(1) => Some(Alignment::Right),
                    Some(_) => Some(Alignment::Center),
                })
                .sign(match <Option<bool> as Arbitrary>::any() {
                    None => None,
                    Some(true) => Some(Sign::Plus),
                    Some(false) => Some(Sign::Minus),
                })
                .debug_as_hex(match <Option<bool> as Arbitrary>::any() {
                    None => None,
                    Some(true) => Some(DebugAsHex::Upper),
                    Some(false) => Some(DebugAsHex::Lower),
                });
            core_path::fmt::Formatter::new(sink, options)
        }

        /// Creates a symbolic value *bounded* by `N`. Bounded means `|T| <= N`. The type
        /// implementing BoundedArbitrary decides exactly what size means for them.
        ///
        /// *Note*: Any proof using a bounded symbolic value is only valid up to that bound.
        #[kanitool::fn_marker = "BoundedAnyModel"]
        #[inline(always)]
        pub fn bounded_any<T: BoundedArbitrary, const N: usize>() -> T {
            T::bounded_any::<N>()
        }

        /// This function is only used for function contract instrumentation.
        /// It behaves exaclty like `kani::any<T>()`, except it will check for the trait bounds
        /// at compilation time. It allows us to avoid type checking errors while using function
        /// contracts only for verification.
        #[kanitool::fn_marker = "AnyModifiesIntrinsic"]
        #[inline(never)]
        #[doc(hidden)]
        pub fn any_modifies<T>() -> T {
            // This function should not be reachable: Kani replaces every call to it in the
            // contract replacements that a harness may run (a verified stub, or the recursive
            // calls of the function under verification). We mark this as unreachable to make
            // sure Kani doesn't report any false positives.
            unreachable!()
        }

        /// This creates a symbolic *valid* value of type `T`.
        /// The value is constrained to be a value accepted by the predicate passed to the filter.
        /// You can assign the return value of this function to a variable that you want to make symbolic.
        ///
        /// # Example:
        ///
        /// In the snippet below, we are verifying the behavior of the function `fn_under_verification`
        /// under all possible `u8` input values between 0 and 12.
        ///
        /// ```no_run
        /// # use std::num::NonZeroU8;
        /// # use crate::kani;
        /// #
        /// # fn fn_under_verification(_: u8) {}
        /// let inputA: u8 = kani::any_where(|x| *x < 12);
        /// fn_under_verification(inputA);
        /// ```
        ///
        /// Note: This is a safe construct and can only be used with types that implement the `Arbitrary`
        /// trait. The Arbitrary trait is used to build a symbolic value that represents all possible
        /// valid values for type `T`.
        #[inline(always)]
        pub fn any_where<T: Arbitrary, F: FnOnce(&T) -> bool>(f: F) -> T {
            let result = T::any();
            assume(f(&result));
            result
        }

        /// This function creates a symbolic value of type `T`. This may result in an invalid value.
        ///
        /// # Safety
        ///
        /// This function is unsafe and it may represent invalid `T` values which can lead to many
        /// undesirable undefined behaviors. Because of that, this function can only be used
        /// internally when we can guarantee that the type T has no restriction regarding its bit level
        /// representation.
        ///
        /// This function is also used to find concrete values in the CBMC output trace
        /// and return those concrete values in concrete playback mode.
        ///
        /// Note that SIZE_T must be equal the size of type T in bytes.
        #[inline(never)]
        #[cfg(not(feature = "concrete_playback"))]
        unsafe fn any_raw_internal<T: Copy>() -> T {
            any_raw::<T>()
        }

        /// This is the same as [any_raw_internal] for verification flow, but not for concrete playback.
        #[inline(never)]
        #[cfg(not(feature = "concrete_playback"))]
        unsafe fn any_raw_array<T: Copy, const N: usize>() -> [T; N] {
            any_raw::<[T; N]>()
        }

        #[cfg(feature = "concrete_playback")]
        use concrete_playback::{any_raw_array, any_raw_internal};

        /// This low-level function returns nondet bytes of size T.
        #[kanitool::fn_marker = "AnyRawHook"]
        #[inline(never)]
        #[allow(dead_code)]
        fn any_raw<T: Copy>() -> T {
            kani_intrinsic()
        }

        /// Function used to generate panic with a static message as this is the only one currently
        /// supported by Kani display.
        ///
        /// During verification this will get replaced by `assert(false)`. For concrete executions, we just
        /// invoke the regular `core::panic!()` function. This function is used by our standard library
        /// overrides, but not the other way around.
        #[inline(never)]
        #[kanitool::fn_marker = "PanicHook"]
        #[doc(hidden)]
        pub const fn panic(message: &'static str) -> ! {
            panic!("{}", message)
        }

        /// A Rust assertion: like [`assert`], but a failure is a panic rather than a Kani check.
        ///
        /// Kani's `assert!`, `assert_eq!` and `assert_ne!` overrides call this function, so
        /// `#[kani::should_panic]` and `--prove-safety-only` treat their failures as panics, and
        /// treat `kani::assert` failures as failed checks. For concrete executions, it invokes the
        /// regular `core::assert!()` macro.
        #[inline(never)]
        #[kanitool::fn_marker = "PanicAssertHook"]
        #[doc(hidden)]
        pub const fn panic_assert(cond: bool, msg: &'static str) {
            assert!(cond, "{}", msg);
        }

        #[doc(hidden)]
        #[allow(dead_code)]
        #[kanitool::fn_marker = "SafetyCheckHook"]
        #[inline(never)]
        pub(crate) fn safety_check(cond: bool, msg: &'static str) {
            #[cfg(not(feature = "concrete_playback"))]
            return kani_intrinsic();

            #[cfg(feature = "concrete_playback")]
            assert!(cond, "Safety check failed: {msg}");
        }

        #[doc(hidden)]
        #[allow(dead_code)]
        #[kanitool::fn_marker = "SafetyCheckNoAssumeHook"]
        #[inline(never)]
        pub(crate) fn safety_check_no_assume(cond: bool, msg: &'static str) {
            #[cfg(not(feature = "concrete_playback"))]
            return kani_intrinsic();

            #[cfg(feature = "concrete_playback")]
            assert!(cond, "Safety check failed: {msg}");
        }

        /// Whether the function that calls this is the instance of the function under contract
        /// verification whose `modifies` clause the contract instrumentation enforces in this
        /// harness. Kani picks that instance after it transforms the bodies, so it generates the
        /// result with the code of the caller (see `internal::contract_check_mode`).
        #[doc(hidden)]
        #[allow(dead_code)]
        #[kanitool::fn_marker = "IsEnforcedContractInstanceHook"]
        #[inline(never)]
        pub(crate) fn is_enforced_contract_instance() -> bool {
            #[cfg(not(feature = "concrete_playback"))]
            return kani_intrinsic();

            #[cfg(feature = "concrete_playback")]
            true
        }

        /// This should indicate that Kani does not support a certain operation.
        #[doc(hidden)]
        #[allow(dead_code)]
        #[kanitool::fn_marker = "UnsupportedCheckHook"]
        #[inline(never)]
        #[allow(clippy::diverging_sub_expression)]
        pub(crate) fn unsupported(msg: &'static str) -> ! {
            #[cfg(not(feature = "concrete_playback"))]
            return kani_intrinsic();

            #[cfg(feature = "concrete_playback")]
            unimplemented!("Unsupported Kani operation: {msg}")
        }

        /// An empty body that can be used to define Kani intrinsic functions.
        ///
        /// A Kani intrinsic is a function that is interpreted by Kani compiler.
        /// While we could use `unreachable!()` or `panic!()` as the body of a kani intrinsic
        /// function, both cause Kani to produce a warning since we don't support caller location.
        /// (see https://github.com/model-checking/kani/issues/2010).
        ///
        /// This function is dead, since its caller is always  handled via a hook anyway,
        /// so we just need to put a body that rustc does not complain about.
        /// An infinite loop works out nicely.
        fn kani_intrinsic<T>() -> T {
            #[allow(clippy::empty_loop)]
            loop {}
        }

        #[doc(hidden)]
        pub mod internal {
            use crate::kani::Arbitrary;
            use core::ptr;

            /// Helper trait for code generation for `modifies` contracts.
            ///
            /// We allow the user to provide us with a pointer-like object that we convert as needed.
            #[doc(hidden)]
            pub trait Pointer {
                /// Type of the pointed-to data
                type Inner: ?Sized;

                /// used for havocking on replecement of a `modifies` clause.
                unsafe fn assignable(self) -> *mut Self::Inner;
            }

            impl<T: ?Sized> Pointer for &T {
                type Inner = T;
                unsafe fn assignable(self) -> *mut Self::Inner {
                    self as *const T as *mut T
                }
            }

            impl<T: ?Sized> Pointer for &mut T {
                type Inner = T;

                unsafe fn assignable(self) -> *mut Self::Inner {
                    self as *mut T
                }
            }

            impl<T: ?Sized> Pointer for *const T {
                type Inner = T;

                unsafe fn assignable(self) -> *mut Self::Inner {
                    self as *mut T
                }
            }

            impl<T: ?Sized> Pointer for *mut T {
                type Inner = T;
                unsafe fn assignable(self) -> *mut Self::Inner {
                    self
                }
            }

            /// Used to hold the bodies of automatically generated harnesses.
            #[kanitool::fn_marker = "AutomaticHarnessIntrinsic"]
            pub fn automatic_harness() {
                super::kani_intrinsic()
            }

            /// A way to break the ownerhip rules. Only used by contracts where we can
            /// guarantee it is done safely.
            #[inline(never)]
            #[doc(hidden)]
            #[kanitool::fn_marker = "UntrackedDerefHook"]
            pub fn untracked_deref<T>(_: &T) -> T {
                todo!()
            }

            /// CBMC contracts currently has a limitation where `free` has to be in scope.
            /// However, if there is no dynamic allocation in the harness, slicing removes `free` from the
            /// scope.
            ///
            /// Thus, this function will basically translate into:
            /// ```c
            /// // This is a no-op.
            /// free(NULL);
            /// ```
            #[inline(never)]
            #[doc(hidden)]
            #[kanitool::fn_marker = "InitContractsHook"]
            pub fn init_contracts() {}

            /// Forget `closure` without dropping the values that it captures by value.
            ///
            /// A contract replacement builds a closure with the body of the function, which it
            /// never calls, to take out of the replacement the arguments that the body consumes,
            /// and forgets it, so that their destructors do not run. The contract describes
            /// what happens to these arguments. The `FnOnce` bound makes the compiler infer the
            /// closure as `FnOnce`, like the closures of the contract (see #3764).
            #[doc(hidden)]
            #[inline(always)]
            pub fn forget_captures<T, F: FnOnce() -> T>(closure: F) {
                core::mem::forget(closure)
            }

            /// Keep a value that `old` saves without ever dropping it: the program does not have
            /// the value, so its destructor is not part of the program's behavior. The contract
            /// macros read it through `Deref`.
            #[doc(hidden)]
            #[inline(always)]
            pub fn keep_saved_value<T>(value: T) -> core::mem::ManuallyDrop<T> {
                core::mem::ManuallyDrop::new(value)
            }

            /// This should only be used within contracts. The intent is to
            /// perform type inference on a closure's argument
            #[doc(hidden)]
            pub fn apply_closure<T, U: Fn(&T) -> bool>(f: U, x: &T) -> bool {
                f(x)
            }

            /// Recieves a reference to a pointer-like object and assigns kani::any_modifies to that object.
            /// Only for use within function contracts and will not be replaced if the recursive or function stub
            /// replace contracts are not used.
            #[kanitool::fn_marker = "WriteAnyIntrinsic"]
            #[inline(never)]
            #[doc(hidden)]
            pub unsafe fn write_any<T: ?Sized>(_pointer: *mut T) {
                // This function should not be reachable: Kani replaces every call to it in the
                // contract replacements that a harness may run. We mark this as unreachable to
                // make sure Kani doesn't report any false positives.
                super::kani_intrinsic()
            }

            /// Fill in a slice with kani::any.
            /// Intended as a post compilation replacement for write_any
            ///
            /// Each element is written through a raw pointer with `write_any_slim`, so the target
            /// may hold uninitialized memory under `-Z uninit-checks`, see
            /// <https://github.com/model-checking/kani/issues/5181>.
            #[kanitool::fn_marker = "WriteAnySliceModel"]
            #[inline(always)]
            pub unsafe fn write_any_slice<T: Arbitrary>(slice: *mut [T]) {
                let data = slice.cast::<T>();
                let len = slice.len();
                let size = match len.checked_mul(core::mem::size_of::<T>()) {
                    Some(size) if size <= isize::MAX as usize => size,
                    _ => {
                        super::safety_check(
                            false,
                            "Slice modifies target size must not exceed isize::MAX",
                        );
                        return;
                    }
                };

                // A slice pointer must be aligned and non-null even when the slice is empty.
                // A nonempty byte range must be allocated before any element is written.
                super::safety_check(data.is_aligned(), "Slice modifies target must be aligned");
                super::safety_check(!data.is_null(), "Slice modifies target must be non-null");
                super::safety_check(
                    // SAFETY: only used as an assertion.
                    size == 0 || unsafe { super::mem::is_allocated(data.cast::<()>(), size) },
                    "Slice modifies target must be allocated",
                );
                for i in 0..len {
                    // SAFETY: the element is within the target checked above.
                    unsafe { write_any_slim(data.add(i)) };
                }
            }

            /// Fill in a pointer with kani::any.
            /// Intended as a post compilation replacement for write_any
            #[kanitool::fn_marker = "WriteAnySlimModel"]
            #[inline(always)]
            pub unsafe fn write_any_slim<T: Arbitrary>(pointer: *mut T) {
                ptr::write(pointer, T::any())
            }

            /// Fill in a str with kani::any.
            /// Intended as a post compilation replacement for write_any.
            /// Not yet implemented
            #[kanitool::fn_marker = "WriteAnyStrModel"]
            #[inline(always)]
            pub unsafe fn write_any_str(_s: *mut str) {
                //TODO: strings introduce new UB
                //(*s).as_bytes_mut().fill_with(u8::any)
                //TODO: String validation
                unimplemented!("Kani does not support creating arbitrary `str`")
            }

            /// Function that calls a closure used to implement contracts.
            ///
            /// In contracts, we cannot invoke the generated closures directly, instead, we call register
            /// contract. This function is a no-op. However, in the reality, we do want to call the closure,
            /// so we swap the register body by this function body.
            #[doc(hidden)]
            #[allow(dead_code)]
            #[kanitool::fn_marker = "RunContractModel"]
            fn run_contract_fn<T, F: FnOnce() -> T>(func: F) -> T {
                func()
            }

            /// Function that calls a closure used to implement loop contracts.
            ///
            /// In contracts, we cannot invoke the generated closures directly, instead, we call register
            /// contract. This function is a no-op. However, in the reality, we do want to call the closure,
            /// so we swap the register body by this function body.
            #[doc(hidden)]
            #[allow(dead_code)]
            #[kanitool::fn_marker = "RunLoopContractModel"]
            fn run_loop_contract_fn<F: Fn() -> bool>(func: &F, _transformed: usize) -> bool {
                // The evaluation of a loop invariant is a clause evaluation. The closure ends
                // with the check, which reports a failure at the invariant. The check here also
                // runs after a `return` from the closure, e.g. one that a macro hides.
                enter_contract_clause();
                let result = clause_effects_check(func());
                exit_contract_clause();
                result
            }

            /// Evaluates a call-site loop invariant closure (arity 0) attached to an inlined
            /// callee/combinator loop (`kani#4893`).
            #[doc(hidden)]
            #[allow(dead_code)]
            #[inline(never)]
            #[kanitool::fn_marker = "RunCalleeLoopContract0Model"]
            fn run_callee_loop_contract_0<F: Fn() -> bool>(func: &F) -> bool {
                enter_contract_clause();
                let result = clause_effects_check(func());
                exit_contract_clause();
                result
            }

            /// Evaluates a call-site loop invariant closure (arity 1: accumulator/collection)
            /// attached to an inlined callee/combinator loop (`kani#4893`).
            #[doc(hidden)]
            #[allow(dead_code)]
            #[inline(never)]
            #[kanitool::fn_marker = "RunCalleeLoopContract1Model"]
            fn run_callee_loop_contract_1<F: Fn(&A) -> bool, A>(func: &F, acc: &A) -> bool {
                enter_contract_clause();
                let result = clause_effects_check(func(acc));
                exit_contract_clause();
                result
            }

            /// Evaluates a call-site loop invariant closure (arity 2: accumulator and iterator)
            /// attached to an inlined callee/combinator loop (`kani#4893`).
            #[doc(hidden)]
            #[allow(dead_code)]
            #[inline(never)]
            #[kanitool::fn_marker = "RunCalleeLoopContract2Model"]
            fn run_callee_loop_contract_2<F: Fn(&A, &I) -> bool, A, I>(
                func: &F,
                acc: &A,
                iter: &I,
            ) -> bool {
                enter_contract_clause();
                let result = clause_effects_check(func(acc, iter));
                exit_contract_clause();
                result
            }

            /// This is used by contracts to select which version of the contract to use during codegen.
            #[doc(hidden)]
            pub type Mode = u8;

            /// Keep the original body.
            pub const ORIGINAL: Mode = 0;

            /// Run the check of the function under contract verification.
            pub const SIMPLE_CHECK: Mode = 2;

            /// Stub the body with its contract.
            pub const REPLACE: Mode = 3;

            /// Insert the contract into the body of the function as assertion(s).
            pub const ASSERT: Mode = 4;

            /// Fail verification: the function under contract verification re-entered itself,
            /// but Kani did not detect this recursion at compile time, so it cannot use the
            /// contract for the recursive call. Only used as the `reentry` mode of
            /// [contract_check_mode]; the compiler checks for this value after the call.
            pub const UNDETECTED_RECURSION: Mode = 5;

            /// Fail verification, and then check the contract as for `SIMPLE_CHECK`: the harness
            /// called the function under contract verification again after the check of an
            /// earlier call ended, which starts a second check. Only returned by
            /// [contract_check_mode]; the compiler checks for this value after the call.
            pub const SECOND_CHECK: Mode = 6;

            /// Fail verification, and then check the contract as for `SIMPLE_CHECK`: the first
            /// check of the harness starts on an instance of the function under contract
            /// verification whose `modifies` clause the contract instrumentation does not
            /// enforce. Only returned by [contract_check_mode]; the compiler checks for this
            /// value after the call.
            pub const UNENFORCED_CHECK: Mode = 7;

            /// Identifies the instance of the function under contract verification whose
            /// check is in progress, or `0` if none is. Set by [contract_check_mode] when the
            /// harness calls the function, and cleared by [end_contract_check] when the check
            /// returns. A call made while the check is in progress is a re-entry if it is a
            /// call to the same instance, and any other call otherwise.
            ///
            /// Like `CONTRACT_CLAUSE_DEPTH`, the state is verifier-internal (hence the
            /// `__CPROVER_` symbol prefix, see `CONTRACT_CLAUSE_DEPTH`).
            #[unsafe(export_name = "__CPROVER_kani_contract_checked_instance")]
            static mut CONTRACT_CHECKED_INSTANCE: usize = 0;

            /// Whether a contract check started in this run. Set by [contract_check_mode] with
            /// `CONTRACT_CHECKED_INSTANCE`, and never cleared.
            ///
            /// A harness checks the contract of one call, and the instrumentation enforces the
            /// frame of one instance. So [contract_check_mode] returns `SECOND_CHECK` for any
            /// later check, which fails verification.
            ///
            /// Like `CONTRACT_CLAUSE_DEPTH`, the state is verifier-internal (hence the
            /// `__CPROVER_` symbol prefix, see `CONTRACT_CLAUSE_DEPTH`).
            #[unsafe(export_name = "__CPROVER_kani_contract_check_started")]
            static mut CONTRACT_CHECK_STARTED: bool = false;

            /// The mode of a call to an instance of the function under contract verification.
            ///
            /// Kani replaces the mode selection of every instance of that function with a call
            /// to this function, where `instance` is a nonzero identifier of the instance. The
            /// first call checks the contract (`SIMPLE_CHECK`) and records the instance. While
            /// the check is in progress, a call to the same instance is a re-entry and uses
            /// `reentry` (`REPLACE` to apply the contract as induction hypothesis, or
            /// `UNDETECTED_RECURSION` if Kani did not detect the recursion at compile time), and
            /// a call to another instance uses `nested`. A call after the check ended would
            /// start a second check, and fails verification (`SECOND_CHECK`, see
            /// `CONTRACT_CHECK_STARTED`).
            ///
            /// `enforced` says whether `instance` is the instance whose `modifies` clause the
            /// contract instrumentation enforces (see `check_contract_instance` in kani-compiler).
            /// A first check that starts on another instance would not have its frame checked, so
            /// it fails verification (`UNENFORCED_CHECK`).
            ///
            /// Calls made while evaluating a contract clause use the original body, and do not
            /// start a check. The exception is a re-entry that Kani did not detect at compile
            /// time: like a re-entry from the body, it uses `UNDETECTED_RECURSION`, so that every
            /// recursion that Kani misses fails verification.
            ///
            /// The first call also reaches an internal cover (see `internal_cover`),
            /// which kani-driver recognizes by its location without a file, its description
            /// (`kani_metadata::CONTRACT_VACUITY_COVER`) and this function: if no execution
            /// reaches it, the harness checks nothing, and kani-driver reports it as vacuous.
            ///
            /// See [enter_contract_clause] regarding the symbol name.
            ///
            /// It only reads and writes the contract state in statics, whose addresses are
            /// always valid, so Kani does not add pointer checks to it (as for the functions of
            /// `mem_init`). The same holds for [end_contract_check].
            #[doc(hidden)]
            #[inline(never)]
            #[kanitool::fn_marker = "ContractCheckModeModel"]
            #[kanitool::disable_checks(pointer)]
            #[unsafe(export_name = "__VERIFIER_kani_contract_check_mode")]
            pub fn contract_check_mode(
                instance: usize,
                reentry: Mode,
                nested: Mode,
                enforced: bool,
            ) -> Mode {
                unsafe {
                    if CONTRACT_CLAUSE_DEPTH > 0 {
                        if CONTRACT_CHECKED_INSTANCE == instance && reentry == UNDETECTED_RECURSION
                        {
                            UNDETECTED_RECURSION
                        } else {
                            ORIGINAL
                        }
                    } else if CONTRACT_CHECKED_INSTANCE == 0 {
                        CONTRACT_CHECKED_INSTANCE = instance;
                        if CONTRACT_CHECK_STARTED {
                            SECOND_CHECK
                        } else {
                            CONTRACT_CHECK_STARTED = true;
                            super::internal_cover(
                                true,
                                "proof_for_contract: an execution reaches the contract check",
                            );
                            if enforced { SIMPLE_CHECK } else { UNENFORCED_CHECK }
                        }
                    } else if CONTRACT_CHECKED_INSTANCE == instance {
                        reentry
                    } else {
                        nested
                    }
                }
            }

            /// Mark that the contract check started by [contract_check_mode] assumed the
            /// precondition, and is about to run the body. The check closure calls this function
            /// right before it calls the body.
            ///
            /// It reaches an internal cover (see `internal_cover`), which kani-driver
            /// recognizes by its location without a file, its description
            /// (`kani_metadata::CONTRACT_PRECONDITION_COVER`) and this function: if an execution
            /// reaches the check but none reaches this cover, no input of the harness satisfies
            /// the precondition, so the check checks nothing, and kani-driver reports the harness
            /// as vacuous.
            #[doc(hidden)]
            #[inline(never)]
            pub fn contract_precondition_holds() {
                super::internal_cover(
                    true,
                    "proof_for_contract: an execution satisfies the precondition of the contract",
                );
            }

            /// Mark the end of the contract check started by [contract_check_mode].
            ///
            /// See [enter_contract_clause] regarding the symbol name.
            #[doc(hidden)]
            #[inline(never)]
            #[kanitool::fn_marker = "EndContractCheckModel"]
            #[kanitool::disable_checks(pointer)]
            #[unsafe(export_name = "__VERIFIER_kani_end_contract_check")]
            pub fn end_contract_check() {
                unsafe {
                    CONTRACT_CHECKED_INSTANCE = 0;
                }
            }

            /// Run the check closure of the function under contract verification, then mark
            /// the end of the check. Kani uses this body for `kani_register_contract` when it
            /// registers that closure.
            #[doc(hidden)]
            #[allow(dead_code)]
            #[kanitool::fn_marker = "RunContractCheckModel"]
            fn run_contract_check_fn<T, F: FnOnce() -> T>(func: F) -> T {
                let result = func();
                end_contract_check();
                result
            }

            /// Tracks whether execution is currently evaluating a contract
            /// clause (requires / ensures / modifies expression). Nesting is
            /// possible when a clause calls a function whose own contract
            /// clauses are evaluated, hence a depth counter rather than a
            /// flag. Verification is single-threaded, so a static is sound.
            ///
            /// The `__CPROVER_` linker-symbol prefix marks the storage as a
            /// verifier-internal object. This mirrors the naming applied to
            /// `enter_contract_clause` / `exit_contract_clause` below and is
            /// the reason `in_contract_clause` can be queried at every call
            /// dispatch (including OUTSIDE any enter/exit bracket) without
            /// risking a spuriously-nonzero havocked value causing a call to
            /// be mis-dispatched to the original body.
            ///
            /// The prefix also keeps CBMC from havocking the static: its
            /// `--nondet-static` (which the contract instrumentation applies
            /// to the other statics) skips `__CPROVER_` symbols. So the static
            /// keeps its zero initializer, which CBMC applies once, before
            /// the harness runs. The same holds for the other contract state
            /// in this module. Kani does not reset this state when a harness
            /// starts: a harness is also an ordinary function, which the code
            /// under verification may call while a contract check is in
            /// progress, and such a call must not change the state of that
            /// check.
            #[unsafe(export_name = "__CPROVER_kani_contract_clause_depth")]
            static mut CONTRACT_CLAUSE_DEPTH: usize = 0;

            /// Whether a panic is permitted by the `panics_only_if` / `panics_if` clauses of the
            /// function under contract verification, for the current call. In a
            /// `proof_for_contract` harness whose target has one of these clauses, Kani checks
            /// this flag at every panic site, instead of failing unconditionally.
            ///
            /// Like `CONTRACT_CLAUSE_DEPTH`, the state is verifier-internal (hence the
            /// `__CPROVER_` symbol prefixes, see `CONTRACT_CLAUSE_DEPTH`). Kani's compiler
            /// refers to this symbol by name.
            #[unsafe(export_name = "__CPROVER_kani_panic_permitted")]
            static mut PANIC_PERMITTED: bool = false;
            /// Whether a `panics_only_if` condition was recorded for the current call.
            #[unsafe(export_name = "__CPROVER_kani_panics_only_if_set")]
            static mut PANICS_ONLY_IF_SET: bool = false;
            /// The recorded `panics_only_if` condition.
            #[unsafe(export_name = "__CPROVER_kani_panics_only_if")]
            static mut PANICS_ONLY_IF: bool = false;
            /// The recorded `panics_if` condition, `false` if there is none.
            #[unsafe(export_name = "__CPROVER_kani_panics_if")]
            static mut PANICS_IF: bool = false;

            /// The panic-permission state of a call, saved on entry and restored on return.
            #[doc(hidden)]
            #[derive(Clone, Copy)]
            pub struct PanicPermission {
                only_if_set: bool,
                only_if: bool,
                must: bool,
            }

            /// Record the `panics_only_if` condition of the function under contract
            /// verification, on entry. Returns the state to restore on return.
            ///
            /// A panic is permitted if the `panics_only_if` condition holds or, without a
            /// `panics_only_if` clause, if the `panics_if` condition holds. All accesses to the
            /// state happen directly in the `__VERIFIER`-named functions, so that CBMC's
            /// contract instrumentation does not check them against the write set of the
            /// function under contract (see [enter_contract_clause]).
            #[doc(hidden)]
            #[inline(never)]
            #[kanitool::fn_marker = "SetPanicsOnlyIfModel"]
            #[unsafe(export_name = "__VERIFIER_kani_set_panics_only_if")]
            pub fn set_panics_only_if(cond: bool) -> PanicPermission {
                unsafe {
                    let prev = PanicPermission {
                        only_if_set: PANICS_ONLY_IF_SET,
                        only_if: PANICS_ONLY_IF,
                        must: PANICS_IF,
                    };
                    PANICS_ONLY_IF_SET = true;
                    PANICS_ONLY_IF = cond;
                    PANIC_PERMITTED = cond;
                    prev
                }
            }

            /// Record the `panics_if` condition of the function under contract verification,
            /// on entry. Returns the state to restore on return.
            #[doc(hidden)]
            #[inline(never)]
            #[kanitool::fn_marker = "SetPanicsIfModel"]
            #[unsafe(export_name = "__VERIFIER_kani_set_panics_if")]
            pub fn set_panics_if(cond: bool) -> PanicPermission {
                unsafe {
                    let prev = PanicPermission {
                        only_if_set: PANICS_ONLY_IF_SET,
                        only_if: PANICS_ONLY_IF,
                        must: PANICS_IF,
                    };
                    PANICS_IF = cond;
                    PANIC_PERMITTED = if PANICS_ONLY_IF_SET { PANICS_ONLY_IF } else { cond };
                    prev
                }
            }

            /// Restore the panic-permission state saved by [set_panics_only_if] or
            /// [set_panics_if], when the function returns.
            #[doc(hidden)]
            #[inline(never)]
            #[kanitool::fn_marker = "RestorePanicPermissionModel"]
            #[unsafe(export_name = "__VERIFIER_kani_restore_panic_permission")]
            pub fn restore_panic_permission(prev: PanicPermission) {
                unsafe {
                    PANICS_ONLY_IF_SET = prev.only_if_set;
                    PANICS_ONLY_IF = prev.only_if;
                    PANICS_IF = prev.must;
                    PANIC_PERMITTED = if prev.only_if_set { prev.only_if } else { prev.must };
                }
            }

            /// Marks the beginning of the evaluation of a contract clause.
            /// Inserted by the contract macros around every clause expression.
            ///
            /// The `__VERIFIER` symbol prefix makes CBMC's function-contract
            /// instrumentation (DFCC) treat this function as
            /// verification-internal (see `dfcc_is_cprover_function_symbol`),
            /// so the counter update is not flagged as an illegal side effect
            /// (assigns-clause violation) of a function under contract
            /// checking.
            #[doc(hidden)]
            #[inline(never)]
            #[kanitool::fn_marker = "EnterContractClauseModel"]
            #[unsafe(export_name = "__VERIFIER_kani_enter_contract_clause")]
            pub fn enter_contract_clause() {
                // Saturating arithmetic is used defensively so that even if
                // the underlying static were to be havocked (which the
                // `__CPROVER_` symbol prefix on `CONTRACT_CLAUSE_DEPTH`
                // aims to prevent), enter/exit calls remain well-defined
                // and cannot silently wrap. Within an enter/exit bracket
                // the depth is guaranteed >= 1 regardless of the initial
                // value.
                unsafe {
                    let depth = CONTRACT_CLAUSE_DEPTH;
                    if depth < usize::MAX {
                        CONTRACT_CLAUSE_DEPTH = depth + 1;
                    }
                }
                // Every evaluation, also a nested one, may be the one that the effect check
                // tracks: the hook reads the depth of the evaluation that starts.
                clause_effects_enter();
            }

            /// Marks the end of the evaluation of a contract clause.
            ///
            /// See [enter_contract_clause] regarding the symbol name.
            #[doc(hidden)]
            #[inline(never)]
            #[kanitool::fn_marker = "ExitContractClauseModel"]
            #[unsafe(export_name = "__VERIFIER_kani_exit_contract_clause")]
            pub fn exit_contract_clause() {
                // The hook reads the depth of the evaluation that ends.
                clause_effects_exit();
                unsafe {
                    let depth = CONTRACT_CLAUSE_DEPTH;
                    if depth > 0 {
                        CONTRACT_CLAUSE_DEPTH = depth - 1;
                    }
                }
            }

            // The clause effect check: a clause evaluation must leave every object that existed
            // when it started as it found it, also an evaluation nested in another one. The check
            // tracks one evaluation at a time, chosen nondeterministically when it starts, at any
            // depth. The tracked evaluation chooses one object nondeterministically. The first
            // write to that object, if the evaluation did not create it, saves one of its bytes,
            // also chosen nondeterministically, and the end of the evaluation checks that the byte
            // has its saved value. Over all choices, this checks every byte of every object for
            // every evaluation. The `ClauseEffectPass` of the compiler inserts the calls to these
            // functions, and codegen implements the hooks. See
            // `docs/src/contract-clause-effects.md`.
            //
            // The state is verifier-internal (`__CPROVER_kani_clause_*` symbols, created by
            // codegen), like `CONTRACT_CLAUSE_DEPTH`. Only the `__VERIFIER` functions below and
            // `enter_contract_clause` / `exit_contract_clause` write it, so that DFCC does not
            // check those writes against the frame of the function under contract.

            /// Start a clause evaluation: if the check tracks none, choose whether to track this
            /// one, and its object.
            #[doc(hidden)]
            #[inline(never)]
            #[kanitool::fn_marker = "ClauseEffectsEnterHook"]
            fn clause_effects_enter() {}

            /// End a clause evaluation: stop the effect tracking if the check tracks this one.
            #[doc(hidden)]
            #[inline(never)]
            #[kanitool::fn_marker = "ClauseEffectsExitHook"]
            fn clause_effects_exit() {}

            /// Check, at the end of a clause, that its evaluation left the byte that it tracks
            /// unchanged, and return `value`, the value of the clause. The contract macros call
            /// it after the value of the clause is computed and its temporaries are dropped,
            /// before the clause guard is dropped. The value goes through the call, so that the
            /// code that uses it writes it after the evaluation. It only reads the state, so
            /// codegen inlines it, and a failure points at the clause.
            #[doc(hidden)]
            #[inline(never)]
            #[kanitool::fn_marker = "ClauseEffectsCheckHook"]
            pub fn clause_effects_check<T>(value: T) -> T {
                value
            }

            /// Record that the object of `ptr` was created during the clause evaluation.
            #[doc(hidden)]
            #[inline(never)]
            #[kanitool::fn_marker = "ClauseMarkOwnedModel"]
            #[unsafe(export_name = "__VERIFIER_kani_clause_mark_owned")]
            pub fn clause_mark_owned(ptr: *const ()) {
                clause_mark_owned_hook(ptr)
            }

            /// Record a write to the object of `ptr` during a clause evaluation.
            #[doc(hidden)]
            #[inline(never)]
            #[kanitool::fn_marker = "ClauseWriteModel"]
            #[unsafe(export_name = "__VERIFIER_kani_clause_write")]
            pub fn clause_write(ptr: *const ()) {
                clause_write_hook(ptr)
            }

            #[doc(hidden)]
            #[inline(never)]
            #[kanitool::fn_marker = "ClauseMarkOwnedHook"]
            fn clause_mark_owned_hook(_ptr: *const ()) {}

            #[doc(hidden)]
            #[inline(never)]
            #[kanitool::fn_marker = "ClauseWriteHook"]
            fn clause_write_hook(_ptr: *const ()) {}

            /// Check that a deallocation of the object of `ptr` during a clause evaluation is of
            /// an object that the evaluation created. It only reads the state, so codegen inlines
            /// it at the deallocation.
            #[doc(hidden)]
            #[inline(never)]
            #[kanitool::fn_marker = "ClauseDeallocHook"]
            pub fn clause_dealloc(_ptr: *const ()) {}

            /// Fail verification with `msg` if a clause is being evaluated: an operation that a
            /// clause must not perform, such as a call to a foreign function.
            #[doc(hidden)]
            #[inline(never)]
            #[kanitool::fn_marker = "ClauseForbidHook"]
            pub fn clause_forbid(_msg: &'static str) {}

            /// Assume `cond`, for the assumptions of the contract itself: the precondition in a
            /// contract check, and the postcondition in a contract replacement. Unlike
            /// `kani::assume`, it is not checked when a clause is being evaluated, so that a
            /// clause can call a function that is replaced by its contract.
            #[doc(hidden)]
            #[inline(never)]
            #[kanitool::fn_marker = "ContractAssumeHook"]
            pub fn contract_assume(_cond: bool) {}

            /// RAII guard returned by [enter_contract_clause_guard]. Its
            /// `Drop` impl calls [exit_contract_clause] so the counter is
            /// balanced even when the bracketed expression exits its
            /// enclosing function early (via `?` / `return`) or panics-
            /// unwinds. This prevents the depth from leaking to a nonzero
            /// value outside a clause and mis-dispatching later calls.
            ///
            /// The contract macros set `done` once the clause has produced its value. A guard
            /// dropped without it means that the clause left the code that evaluates it before
            /// it produced its value, e.g. by a `return` that a macro call hides from the
            /// compile-time check of the contract macros, so it fails verification.
            #[doc(hidden)]
            pub struct ContractClauseGuard {
                #[doc(hidden)]
                pub done: bool,
            }

            impl Drop for ContractClauseGuard {
                #[inline(never)]
                fn drop(&mut self) {
                    if !self.done {
                        clause_forbid(
                            "contract clause exits early with `return`, `?`, `break` or \
                             `continue`",
                        );
                    }
                    exit_contract_clause();
                }
            }

            /// Increments the clause-depth counter and returns a guard whose
            /// `Drop` decrements it. Used by the contract macros to bracket
            /// clause expressions; see `bracket_clause_expr` in
            /// `library/kani_macros/src/sysroot/contracts/helpers.rs`.
            #[doc(hidden)]
            #[inline(never)]
            pub fn enter_contract_clause_guard() -> ContractClauseGuard {
                enter_contract_clause();
                ContractClauseGuard { done: false }
            }

            /// Whether execution is currently evaluating a contract clause.
            ///
            /// The contract transformation pass dispatches calls to the
            /// function under contract verification to its *original body*
            /// rather than its contract *check* when they occur during clause
            /// evaluation: clauses of other functions in the harness's call
            /// graph may legitimately call the function under verification
            /// (e.g. a postcondition mentioning `NonNull::as_ptr` while
            /// `as_ptr` itself is being verified), and such calls must
            /// neither consume the single top-level contract check nor be
            /// checked inside the clause's write-set context.
            #[doc(hidden)]
            #[inline(never)]
            #[kanitool::fn_marker = "InContractClauseModel"]
            pub fn in_contract_clause() -> bool {
                unsafe { CONTRACT_CLAUSE_DEPTH > 0 }
            }

            /// Creates a non-fatal property with the specified condition and message.
            ///
            /// This check will not impact the program control flow even when it fails.
            ///
            /// # Example:
            ///
            /// ```no_run
            /// let x: bool = kani::any();
            /// let y = !x;
            /// kani::check(x || y, "ORing a boolean variable with its negation must be true");
            /// kani::check(x == y, "A boolean variable is always different than its negation");
            /// kani::cover!(true, "This should still be reachable");
            /// ```
            ///
            #[cfg(not(feature = "concrete_playback"))]
            #[inline(never)]
            #[kanitool::fn_marker = "CheckHook"]
            pub(crate) const fn check(cond: bool, msg: &'static str) {
                let _ = cond;
                let _ = msg;
            }

            #[cfg(feature = "concrete_playback")]
            #[inline(never)]
            #[kanitool::fn_marker = "CheckHook"]
            pub(crate) const fn check(cond: bool, msg: &'static str) {
                assert!(cond, "{}", msg);
            }

            #[crate::kani::unstable_feature(
                feature = "quantifiers",
                issue = 2546,
                reason = "experimental quantifiers"
            )]
            #[inline(never)]
            #[kanitool::fn_marker = "ForallHook"]
            pub fn kani_forall<T, F>(lower_bound: T, upper_bound: T, predicate: F) -> bool
            where
                F: Fn(T) -> bool,
            {
                predicate(lower_bound)
            }

            #[crate::kani::unstable_feature(
                feature = "quantifiers",
                issue = 2546,
                reason = "experimental quantifiers"
            )]
            #[inline(never)]
            #[kanitool::fn_marker = "ExistsHook"]
            pub fn kani_exists<T, F>(lower_bound: T, upper_bound: T, predicate: F) -> bool
            where
                F: Fn(T) -> bool,
            {
                predicate(lower_bound)
            }
        }
    };
}
