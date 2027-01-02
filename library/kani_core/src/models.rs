// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
//! Contains definitions that Kani compiler may use to model functions that are not suitable for
//! verification or functions without a body, such as intrinsics.
//!
//! Note that these are models that Kani uses by default, and they should not be user visible.
//! Thus, we separate them from stubs.
//! TODO: Move SIMD model here.

#[macro_export]
#[allow(clippy::crate_in_macro_def)]
macro_rules! generate_models {
    () => {
        /// Model rustc intrinsics. These definitions are not visible to the crate user.
        /// They are used by Kani's compiler.
        #[allow(dead_code)]
        mod rustc_intrinsics {
            use crate::kani;
            use core::convert::TryFrom;
            use core::ptr::Pointee;

            #[kanitool::fn_marker = "SizeOfValRawModel"]
            pub fn size_of_val_raw<T: ?Sized>(ptr: *const T) -> usize {
                if let Some(size) = kani::mem::checked_size_of_raw(ptr) {
                    size
                } else if core::mem::size_of::<<T as Pointee>::Metadata>() == 0 {
                    kani::panic("cannot compute `size_of_val` for extern types")
                } else {
                    kani::safety_check(false, "failed to compute `size_of_val`");
                    // Unreachable without panic.
                    kani::kani_intrinsic()
                }
            }

            /// `RustcIntrinsicsPass` prepends a diagnostic when rewriting a native assertion
            /// failure to this stub and deliberately keeps the original operands.
            /// The GOTO panic hook intercepts the call, uses operand 0 as the diagnostic,
            /// and evaluates the extra operands for their safety checks.
            #[kanitool::fn_marker = "PanicStub"]
            pub fn panic_stub(t: &str) -> ! {
                // Using an infinite loop here to have the function return the never (`!`) type.
                // We could also use `exit()` / `abort()` but both require depending on std::process.
                loop {}
            }

            /// Model of `core::fmt::Formatter::debug_struct_fields_finish`, which `derive(Debug)`
            /// uses for structs and tuple structs (directly, or through the
            /// `debug_struct_field{1..5}_finish` helpers).
            ///
            /// Since rust-lang/rust#164726, the derive passes all names as one string separated
            /// by spaces, `"Point x y"` for `Point { x, y }` or `"Point"` for a tuple struct, and
            /// the helper finds the names with `memchr`. `memchr` reads the bytes a word at a time
            /// with a loop whose bounds depend on the pointer's alignment, which CBMC cannot fold,
            /// so verifying any derived `Debug` became orders of magnitude slower. This model
            /// splits the names with a byte-by-byte loop over the same string and builds the same
            /// output through the same public builders.
            #[kanitool::fn_marker = "DebugStructFieldsFinishModel"]
            pub fn debug_struct_fields_finish(
                f: &mut core::fmt::Formatter<'_>,
                names: &str,
                values: &[&dyn core::fmt::Debug],
            ) -> core::fmt::Result {
                let bytes = names.as_bytes();
                let mut end = next_space(bytes, 0);
                if end == bytes.len() {
                    // No space: a tuple struct, `names` is its name.
                    let mut builder = f.debug_tuple(names);
                    for value in values {
                        builder.field(value);
                    }
                    return builder.finish();
                }
                let mut builder = f.debug_struct(&names[..end]);
                for value in values {
                    let start = end + 1;
                    end = next_space(bytes, start);
                    builder.field(&names[start..end], value);
                }
                builder.finish()
            }

            /// Model of `core::fmt::Formatter::debug_c_like_enum_write_str`, which
            /// `derive(Debug)` uses for enums of at least five variants that have no fields:
            /// `names` holds every variant name separated by spaces, and the variant's name starts
            /// at `start_index`. It writes the same string as the standard library.
            ///
            /// The model walks the names in order and writes the one that starts at `start_index`,
            /// so each write is of a constant slice of `names`, as with the `match` on variants the
            /// derive generated before rust-lang/rust#164726. Slicing at a nondeterministic
            /// `start_index` instead, as the standard library does, writes a string of
            /// nondeterministic length, which is far more expensive to verify.
            #[kanitool::fn_marker = "DebugCLikeEnumWriteStrModel"]
            pub fn debug_c_like_enum_write_str(
                f: &mut core::fmt::Formatter<'_>,
                names: &str,
                start_index: usize,
            ) -> core::fmt::Result {
                let bytes = names.as_bytes();
                let mut start = 0;
                while start <= bytes.len() {
                    let end = next_space(bytes, start);
                    if start == start_index {
                        return f.write_str(&names[start..end]);
                    }
                    start = end + 1;
                }
                // `start_index` is not the start of a name, which `derive(Debug)` never passes. Do
                // what the standard library does: write from `start_index` to the next space,
                // panicking if `start_index` is out of bounds.
                f.write_str(&names[start_index..next_space(bytes, start_index)])
            }

            /// The index of the first space in `bytes` at or after `start`, or `bytes.len()`.
            fn next_space(bytes: &[u8], start: usize) -> usize {
                let mut i = start;
                while i < bytes.len() && bytes[i] != b' ' {
                    i += 1;
                }
                i
            }

            #[kanitool::fn_marker = "AlignOfValRawModel"]
            pub fn align_of_val_raw<T: ?Sized>(ptr: *const T) -> usize {
                if let Some(size) = kani::mem::checked_align_of_raw(ptr) {
                    size
                } else if core::mem::size_of::<<T as Pointee>::Metadata>() == 0 {
                    kani::panic("cannot compute `align_of_val` for extern types")
                } else {
                    kani::safety_check(false, "failed to compute `align_of_val`");
                    // Unreachable without panic.
                    kani::kani_intrinsic()
                }
            }

            /// Implements core::intrinsics::ptr_offset_from with safety checks in place.
            ///
            /// From original documentation:
            ///
            /// # Safety
            ///
            /// If any of the following conditions are violated, the result is Undefined Behavior:
            ///
            /// * `self` and `origin` must either
            ///
            ///   * point to the same address, or
            ///   * both be *derived from* a pointer to the same allocated object,
            ///     and the memory range between
            ///     the two pointers must be in bounds of that object.
            ///
            /// * The distance between the pointers, in bytes, must be an exact multiple
            ///   of the size of `T`.
            ///
            /// # Panics
            ///
            /// This function panics if `T` is a Zero-Sized Type ("ZST").
            #[kanitool::fn_marker = "PtrOffsetFromModel"]
            pub unsafe fn ptr_offset_from<T>(ptr1: *const T, ptr2: *const T) -> isize {
                // This is not a safety condition.
                kani::assert(core::mem::size_of::<T>() > 0, "Cannot compute offset of a ZST");
                if ptr1 == ptr2 {
                    0
                } else {
                    kani::safety_check(
                        kani::mem::same_allocation_internal(ptr1, ptr2),
                        "Offset result and original pointer should point to the same allocation",
                    );
                    // The offset must fit in isize since this represents the same allocation.
                    let offset_bytes = kani::mem::pointer_offset(ptr1)
                        .wrapping_sub(kani::mem::pointer_offset(ptr2))
                        as isize;
                    let t_size = size_of::<T>() as isize;
                    kani::safety_check(
                        offset_bytes % t_size == 0,
                        "Expected the distance between the pointers, in bytes, to be a
                        multiple of the size of `T`",
                    );
                    offset_bytes / t_size
                }
            }

            #[kanitool::fn_marker = "PtrOffsetFromUnsignedModel"]
            pub unsafe fn ptr_offset_from_unsigned<T>(ptr1: *const T, ptr2: *const T) -> usize {
                let offset = ptr_offset_from(ptr1, ptr2);
                kani::safety_check(offset >= 0, "Expected non-negative distance between pointers");
                offset as usize
            }

            /// The safety conditions of `ptr::swap_nonoverlapping::<T>(x, y, count)`, which the
            /// standard library only checks with its UB checks, which Kani turns off: both pointers
            /// must be aligned, they must be non-null unless no byte is swapped, and the two regions
            /// of `count * size_of::<T>()` bytes must not overlap. `typed_swap_nonoverlapping`, and
            /// so `mem::swap`, swaps through it. Kani inserts a call of this check before each call
            /// of `ptr::swap_nonoverlapping`; the swap itself stays the standard library's.
            #[kanitool::fn_marker = "SwapNonOverlappingCheckModel"]
            pub fn swap_nonoverlapping_check<T>(x: *const T, y: *const T, count: usize) {
                let align = align_of::<T>();
                kani::safety_check(
                    x.addr() % align == 0 && y.addr() % align == 0,
                    "`ptr::swap_nonoverlapping` requires that both pointers are aligned",
                );
                let Some(bytes) = size_of::<T>().checked_mul(count) else {
                    kani::safety_check(
                        false,
                        "`ptr::swap_nonoverlapping`: `size_of::<T>() * count` overflows a usize",
                    );
                    return;
                };
                kani::safety_check(
                    bytes == 0 || (!x.is_null() && !y.is_null()),
                    "`ptr::swap_nonoverlapping` requires that both pointers are non-null",
                );
                kani::safety_check(
                    x.addr().abs_diff(y.addr()) >= bytes,
                    "`ptr::swap_nonoverlapping` requires that the memory regions do not overlap",
                );
            }

            /// An offset model that checks UB.
            #[kanitool::fn_marker = "OffsetModel"]
            pub fn offset<T, P: Ptr<T>, O: ToISize>(ptr: P, offset: O) -> P {
                let t_size = core::mem::size_of::<T>() as isize;
                if t_size == 0 {
                    // It's always safe to perform an offset on a ZST.
                    return ptr;
                }

                // Note that this check must come after the t_size check, c.f. https://github.com/model-checking/kani/issues/3896
                let offset = offset.to_isize();
                if offset == 0 {
                    // It's always safe to perform an offset of length 0.
                    return ptr;
                }

                let (byte_offset, overflow) = offset.overflowing_mul(t_size);
                kani::safety_check(!overflow, "Offset in bytes overflows isize");
                let orig_ptr = ptr.to_const_ptr();
                // The equation below asserts Rust's semantic contract for `offset`:
                // the address of the result must equal the address of the original
                // pointer plus the byte offset, in full-width (2^64) integer
                // arithmetic.
                //
                // Besides documenting that contract, it guards against CBMC's
                // pointer encoding wrapping offsets at
                // 2^(pointer_width - object_bits) rather than 2^pointer_width: for
                // symbolic offsets that are multiples of 2^(64 - object_bits) the
                // pointer addition below aliases back into the allocation, so the
                // same-allocation check alone would pass spuriously and hide
                // genuine UB (https://github.com/model-checking/kani/issues/1150).
                // CBMC fixed this in https://github.com/diffblue/cbmc/pull/9134 by
                // directing out-of-range results to the invalid object at a
                // nondeterministic address (which makes the equation below
                // refutable, so this safety check still fails; the two mechanisms
                // agree); the guard remains necessary for CBMC versions without
                // that fix, and remains correct with it.
                //
                // Implementation notes:
                // * `addr()` (a pointer-to-integer transmute) is deliberately used
                //   here rather than `kani::mem::pointer_offset`: CBMC's simplifier
                //   rewrites `POINTER_OFFSET(p + k)` to `POINTER_OFFSET(p) + k` in
                //   full-width arithmetic, which would make a pointer_offset-based
                //   equation trivially true and hide the wrap again.
                // * This formulation keeps all operations in the pointer domain (no
                //   integer-to-pointer casts, which make the solver case-split the
                //   address over every object and blow up, e.g., on harnesses using
                //   `sort()`).
                let new_ptr = orig_ptr.wrapping_byte_offset(byte_offset);
                let no_wrap = new_ptr.addr() == orig_ptr.addr().wrapping_add_signed(byte_offset);
                kani::safety_check(
                    no_wrap,
                    "Offset result address must equal original pointer address plus offset",
                );
                kani::safety_check(
                    kani::mem::same_allocation_internal(orig_ptr, new_ptr),
                    "Offset result and original pointer must point to the same allocation",
                );
                P::from_const_ptr(new_ptr)
            }

            pub trait Ptr<T> {
                fn to_const_ptr(self) -> *const T;
                fn from_const_ptr(ptr: *const T) -> Self;
            }

            impl<T> Ptr<T> for *const T {
                fn to_const_ptr(self) -> *const T {
                    self
                }
                fn from_const_ptr(ptr: *const T) -> Self {
                    ptr
                }
            }

            impl<T> Ptr<T> for *mut T {
                fn to_const_ptr(self) -> *const T {
                    self
                }
                fn from_const_ptr(ptr: *const T) -> Self {
                    ptr as _
                }
            }

            pub trait ToISize {
                fn to_isize(self) -> isize;
            }

            impl ToISize for isize {
                fn to_isize(self) -> isize {
                    self
                }
            }

            impl ToISize for usize {
                fn to_isize(self) -> isize {
                    if let Ok(val) = self.try_into() {
                        val
                    } else {
                        kani::safety_check(false, "Offset value overflows isize");
                        unreachable!();
                    }
                }
            }
        }

        #[allow(dead_code)]
        mod mem_models {
            use core::ptr::{self, DynMetadata, Pointee};

            /// Retrieve the size of the object pointed by the given raw pointer.
            ///
            /// Where `U` is a trait, and `T` is either equal to `U` or has a tail `U`.
            ///
            /// In cases where `T` is different than `U`,
            /// `T` may have a sized portion, the head, while the unsized portion will be at its
            /// tail.
            ///
            /// Arguments `head_size` and `head_align` represent the size and alignment of the sized
            /// portion.
            /// These values are known at compilation time, and they are extracted by the compiler.
            /// If `T` doesn't have a sized portion, or if `T` is equal to `U`,
            /// `head_size` will be set to `0`, and `head_align` will be set to 1.
            ///
            /// This model is used to implement `checked_size_of_raw`.
            #[kanitool::fn_marker = "SizeOfDynObjectModel"]
            pub(crate) fn size_of_dyn_object<T, U: ?Sized>(
                ptr: *const T,
                head_size: usize,
                head_align: usize,
            ) -> Option<usize>
            where
                T: ?Sized + Pointee<Metadata = DynMetadata<U>>,
            {
                let metadata = ptr::metadata(ptr);
                let align = metadata.align_of().max(head_align);
                if align.is_power_of_two() {
                    let size_dyn = metadata.size_of();
                    let (total, sum_overflow) = size_dyn.overflowing_add(head_size);
                    // Round up size to the nearest multiple of alignment, i.e.: (size + (align - 1)) & -align
                    let (adjust, adjust_overflow) = total.overflowing_add(align.wrapping_sub(1));
                    let adjusted_size = adjust & align.wrapping_neg();
                    if sum_overflow || adjust_overflow || adjusted_size > isize::MAX as _ {
                        None
                    } else {
                        Some(adjusted_size)
                    }
                } else {
                    None
                }
            }

            /// Retrieve the alignment of the object stored in the vtable.
            ///
            /// Where `U` is a trait, and `T` is either equal to `U` or has a tail `U`.
            ///
            /// In cases where `T` is different than `U`,
            /// `T` may have a sized portion, the head, while the unsized portion will be at its
            /// tail.
            ///
            /// `head_align` represents the alignment of the sized portion,
            /// and its value is known at compilation time.
            ///
            /// If `T` doesn't have a sized portion, or if `T` is equal to `U`,
            /// `head_align` will be set to 1.
            ///
            /// This model is used to implement `checked_aligned_of_raw`.
            #[kanitool::fn_marker = "AlignOfDynObjectModel"]
            pub(crate) fn align_of_dyn_object<T, U: ?Sized>(
                ptr: *const T,
                head_align: usize,
            ) -> Option<usize>
            where
                T: ?Sized + Pointee<Metadata = DynMetadata<U>>,
            {
                let align = ptr::metadata(ptr).align_of().max(head_align);
                align.is_power_of_two().then_some(align)
            }

            /// Compute the size of a slice or object with a slice tail.
            ///
            /// The slice length may be a symbolic value which is computed at runtime.
            /// All the other inputs are extracted and validated by Kani compiler,
            /// i.e., these are well known concrete values that should be safe to use.
            /// Example, align is a power-of-two and smaller than isize::MAX.
            ///
            /// Thus, this generate the logic to ensure the size computation does not
            /// does not overflow and it is smaller than `isize::MAX`.
            #[kanitool::fn_marker = "SizeOfSliceObjectModel"]
            pub(crate) fn size_of_slice_object(
                len: usize,
                elem_size: usize,
                head_size: usize,
                align: usize,
            ) -> Option<usize> {
                let (slice_sz, mul_overflow) = elem_size.overflowing_mul(len);
                let (total, sum_overflow) = slice_sz.overflowing_add(head_size);
                // Round up size to the nearest multiple of alignment, i.e.: (size + (align - 1)) & -align
                let (adjust, adjust_overflow) = total.overflowing_add(align.wrapping_sub(1));
                let adjusted_size = adjust & align.wrapping_neg();
                if mul_overflow
                    || sum_overflow
                    || adjust_overflow
                    || adjusted_size > isize::MAX as _
                {
                    None
                } else {
                    Some(adjusted_size)
                }
            }
        }
    };
}
