// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! This module introduces the `Arbitrary` trait as well as implementation for
//! primitive types and other std containers.

use crate::Arbitrary;

impl<T> Arbitrary for std::boxed::Box<T>
where
    T: Arbitrary,
{
    fn any() -> Self {
        Box::new(T::any())
    }
}

impl<T> Arbitrary for std::rc::Rc<T>
where
    T: Arbitrary,
{
    fn any() -> Self {
        std::rc::Rc::new(T::any())
    }
}

impl<T> Arbitrary for std::sync::Arc<T>
where
    T: Arbitrary,
{
    fn any() -> Self {
        std::sync::Arc::new(T::any())
    }
}

/// The models below are used by the compiler to generate nondeterministic
/// `Box<T>`/`Rc<T>`/`Arc<T>` values for automatic harnesses when `T` does not implement
/// `Arbitrary` in source code but the compiler can derive it: the `kani::any::<T>()` calls in
/// their bodies are then replaced with the compiler-synthesized implementation. (For `T`s that
/// do implement `Arbitrary`, the `Arbitrary` implementations above are resolved directly
/// instead.)
/// These models are *optional*: they require `alloc` and thus have no `core::kani`
/// counterpart, c.f. `KaniModel::is_optional`.
#[kanitool::fn_marker = "AnyBoxModel"]
#[inline(never)]
#[doc(hidden)]
pub fn any_box<T: Arbitrary>() -> Box<T> {
    Box::new(crate::any())
}

#[kanitool::fn_marker = "AnyRcModel"]
#[inline(never)]
#[doc(hidden)]
pub fn any_rc<T: Arbitrary>() -> std::rc::Rc<T> {
    std::rc::Rc::new(crate::any())
}

#[kanitool::fn_marker = "AnyArcModel"]
#[inline(never)]
#[doc(hidden)]
pub fn any_arc<T: Arbitrary>() -> std::sync::Arc<T> {
    std::sync::Arc::new(crate::any())
}

impl Arbitrary for std::char::EscapeUnicode {
    fn any() -> Self {
        // Generate any state reachable by consuming a freshly constructed
        // EscapeUnicode iterator from the front.
        let mut escape = char::any().escape_unicode();
        let len = escape.len();

        let front = usize::from(u8::any());
        crate::assume(front <= len);

        if front >= 1 {
            let _ = escape.next();
        }
        if front >= 2 {
            let _ = escape.next();
        }
        if front >= 3 {
            let _ = escape.next();
        }
        if front >= 4 {
            let _ = escape.next();
        }
        if front >= 5 {
            let _ = escape.next();
        }
        if front >= 6 {
            let _ = escape.next();
        }
        if front >= 7 {
            let _ = escape.next();
        }
        if front >= 8 {
            let _ = escape.next();
        }
        if front >= 9 {
            let _ = escape.next();
        }
        if front >= 10 {
            let _ = escape.next();
        }

        escape
    }
}

impl Arbitrary for std::ascii::EscapeDefault {
    fn any() -> Self {
        // Generate any state reachable by consuming a freshly constructed
        // EscapeDefault iterator from either end.
        let mut escape = std::ascii::escape_default(u8::any());
        let len = escape.size_hint().0;

        let front = usize::from(u8::any());
        crate::assume(front <= len);

        let back = usize::from(u8::any());
        crate::assume(back <= len - front);

        // The front/back consumption below is unrolled by hand (EscapeDefault
        // yields at most 4 bytes) rather than written as a loop, so generating
        // an arbitrary value does not require loop unwinding during verification.
        if front >= 1 {
            let _ = escape.next();
        }
        if front >= 2 {
            let _ = escape.next();
        }
        if front >= 3 {
            let _ = escape.next();
        }
        if front >= 4 {
            let _ = escape.next();
        }

        if back >= 1 {
            let _ = escape.next_back();
        }
        if back >= 2 {
            let _ = escape.next_back();
        }
        if back >= 3 {
            let _ = escape.next_back();
        }
        if back >= 4 {
            let _ = escape.next_back();
        }

        escape
    }
}

/// Generate a slice of *unbounded* nondeterministic length: a fresh allocation of
/// nondeterministic size whose contents are nondeterministic, with element validity
/// established by `slice_validity_assume` (a compiler hook that emits a quantified
/// assumption constraining each element's raw bits to the element type's layout niche;
/// a no-op for element types whose every bit pattern is valid, e.g. integers).
///
/// This model is used by the compiler to generate nondeterministic `&[T]` arguments for
/// automatic harnesses (`kani autoharness`) when the element type qualifies; verification
/// results hold for all slice lengths up to CBMC's maximum allocation size (functions that
/// iterate over the slice surface any insufficient loop bound as an unwinding-assertion failure
/// rather than passing silently).
///
/// This model is *optional*: it requires `alloc` and thus has no `core::kani` counterpart,
/// c.f. `KaniModel::is_optional`.
#[kanitool::fn_marker = "AnySliceRefUnboundedModel"]
#[inline(never)]
#[doc(hidden)]
pub fn any_slice_ref_unbounded<T>() -> &'static [T] {
    let len: usize = crate::any();
    let elem = std::mem::size_of::<T>();
    if elem == 0 {
        // ZST slices: no storage needed, any length is fine.
        return unsafe { std::slice::from_raw_parts(std::ptr::NonNull::dangling().as_ptr(), len) };
    }
    let max_bytes = max_allocation_size().min(isize::MAX as usize);
    crate::assume(len <= max_bytes / elem);
    let layout = std::alloc::Layout::array::<T>(len.max(1)).unwrap();
    let ptr = unsafe { std::alloc::alloc(layout) };
    crate::assume(!ptr.is_null());
    slice_validity_assume::<T>(ptr, len);
    unsafe { std::slice::from_raw_parts(ptr as *const T, len) }
}

/// Generate a mutable slice of *unbounded* nondeterministic length: as
/// `any_slice_ref_unbounded`, but returning `&mut [T]`. Each call produces a fresh (leaked)
/// allocation, so the returned slice is exclusive by construction; writes through it are
/// unconstrained by other generated values.
///
/// This model is *optional*: it requires `alloc`, c.f. `KaniModel::is_optional`.
#[kanitool::fn_marker = "AnySliceMutUnboundedModel"]
#[inline(never)]
#[doc(hidden)]
pub fn any_slice_mut_unbounded<T>() -> &'static mut [T] {
    let len: usize = crate::any();
    let elem = std::mem::size_of::<T>();
    if elem == 0 {
        return unsafe {
            std::slice::from_raw_parts_mut(std::ptr::NonNull::dangling().as_ptr(), len)
        };
    }
    let max_bytes = max_allocation_size().min(isize::MAX as usize);
    crate::assume(len <= max_bytes / elem);
    let layout = std::alloc::Layout::array::<T>(len.max(1)).unwrap();
    let ptr = unsafe { std::alloc::alloc(layout) };
    crate::assume(!ptr.is_null());
    slice_validity_assume::<T>(ptr, len);
    unsafe { std::slice::from_raw_parts_mut(ptr as *mut T, len) }
}

/// Generate a `Vec` of *unbounded* nondeterministic length: a fresh allocation of
/// nondeterministic size whose contents are nondeterministic, with element validity
/// established by `slice_validity_assume` (c.f. `any_slice_ref_unbounded`), handed to
/// `Vec::from_raw_parts` with `capacity` equal to the allocated element count (`len.max(1)`
/// for non-ZSTs, since the allocation uses `Layout::array::<T>(len.max(1))` to avoid a
/// zero-sized allocation; `usize::MAX` for ZSTs). The allocation thus came from the global
/// allocator with exactly the layout `Vec`'s safety contract requires for `capacity`, so `Vec`
/// frees it correctly on drop.
///
/// This model is used by the compiler to generate nondeterministic `Vec<T>` arguments for
/// automatic harnesses (`kani autoharness`) when the element type qualifies; verification
/// results hold for all lengths up to CBMC's maximum allocation size. Optional: requires `alloc`.
#[kanitool::fn_marker = "AnyVecUnboundedModel"]
#[inline(never)]
#[doc(hidden)]
pub fn any_vec_unbounded<T>() -> Vec<T> {
    let len: usize = crate::any();
    let elem = std::mem::size_of::<T>();
    if elem == 0 {
        // For ZSTs, Vec never allocates and uses a dangling pointer; constructing from a
        // dangling pointer with any len is the documented pattern (and loop-free, which
        // matters: generation code must not itself be bounded by unwinding).
        return unsafe {
            Vec::from_raw_parts(std::ptr::NonNull::dangling().as_ptr(), len, usize::MAX)
        };
    }
    let max_bytes = max_allocation_size().min(isize::MAX as usize);
    crate::assume(len <= max_bytes / elem);
    let layout = std::alloc::Layout::array::<T>(len.max(1)).unwrap();
    let ptr = unsafe { std::alloc::alloc(layout) };
    crate::assume(!ptr.is_null());
    slice_validity_assume::<T>(ptr, len);
    unsafe { Vec::from_raw_parts(ptr as *mut T, len, len.max(1)) }
}

/// Compiler hook (c.f. `KaniHook::MaxAllocationSize`): return the backend's maximum
/// allocation size in bytes (`__CPROVER_max_malloc_size`, i.e.,
/// `2^(pointer_width - object_bits - 1)`). Constraining generated slice/Vec byte sizes to this
/// domain prevents pointer offsets such as `slice::iter`'s end pointer from overflowing CBMC's
/// pointer-offset encoding.
#[kanitool::fn_marker = "MaxAllocationSizeHook"]
#[inline(never)]
#[doc(hidden)]
fn max_allocation_size() -> usize {
    #[cfg(not(kani))]
    unreachable!("kani::max_allocation_size is a verification-only hook");
    #[cfg(kani)]
    {
        isize::MAX as usize
    }
}

/// Compiler hook (c.f. `KaniHook::SliceValidityAssume`): assume that every element of the
/// `len`-element `T`-array at `ptr` has raw bits within `T`'s layout niche. Lowered directly
/// to a quantified goto assumption; a no-op when `T` has no niche. The default body is
/// unreachable: calls are always intercepted during code generation.
#[kanitool::fn_marker = "SliceValidityAssumeHook"]
#[inline(never)]
#[doc(hidden)]
pub fn slice_validity_assume<T>(_ptr: *const u8, _len: usize) {
    #[cfg(not(kani))]
    unreachable!("kani::slice_validity_assume is a verification-only hook");
}

/// Nondeterministic functions for instantiating `Fn`/`FnMut`/`FnOnce`-bounded type
/// parameters of automatic harnesses: the parameter is instantiated with the *function
/// item type* of the matching-arity model below (function items implement all three `Fn`
/// traits and are zero-sized, so generating the value is trivial). Each call returns a
/// fresh nondeterministic value, which over-approximates the behavior of every real
/// closure with that signature (including stateful `FnMut` closures); verifying the
/// harness against this instantiation therefore covers the function-under-test's own code
/// for any closure behavior.
///
/// These models are *optional* (c.f. `KaniModel::is_optional`).
#[kanitool::fn_marker = "NondetFn0Model"]
#[inline(never)]
#[doc(hidden)]
pub fn nondet_fn0<R: Arbitrary>() -> R {
    crate::any()
}

#[kanitool::fn_marker = "NondetFn1Model"]
#[inline(never)]
#[doc(hidden)]
pub fn nondet_fn1<A, R: Arbitrary>(_a: A) -> R {
    crate::any()
}

#[kanitool::fn_marker = "NondetFn1RefModel"]
#[inline(never)]
#[doc(hidden)]
/// Region-polymorphic: the fn item's late-bound lifetime lets it satisfy HRTB bounds
/// like `for<'a> Fn(&'a T) -> R` that the early-bound by-value models cannot.
pub fn nondet_fn1_ref<T, R: Arbitrary>(_a: &T) -> R {
    crate::any()
}

#[kanitool::fn_marker = "NondetFn2RefRefModel"]
#[inline(never)]
#[doc(hidden)]
pub fn nondet_fn2_ref_ref<A, B, R: Arbitrary>(_a: &A, _b: &B) -> R {
    crate::any()
}

#[kanitool::fn_marker = "NondetFn2RefValModel"]
#[inline(never)]
#[doc(hidden)]
pub fn nondet_fn2_ref_val<A, B, R: Arbitrary>(_a: &A, _b: B) -> R {
    crate::any()
}

#[kanitool::fn_marker = "NondetFn2ValRefModel"]
#[inline(never)]
#[doc(hidden)]
pub fn nondet_fn2_val_ref<A, B, R: Arbitrary>(_a: A, _b: &B) -> R {
    crate::any()
}

#[kanitool::fn_marker = "NondetFn2Model"]
#[inline(never)]
#[doc(hidden)]
pub fn nondet_fn2<A, B, R: Arbitrary>(_a: A, _b: B) -> R {
    crate::any()
}

#[kanitool::fn_marker = "NondetFn3Model"]
#[inline(never)]
#[doc(hidden)]
pub fn nondet_fn3<A, B, C, R: Arbitrary>(_a: A, _b: B, _c: C) -> R {
    crate::any()
}
