// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
#include <stddef.h>
#include <stdint.h>

// Declare functions instead of importing more headers in order to avoid conflicting definitions.
// See https://github.com/model-checking/kani/issues/1774 for more details.
void  free(void *ptr);
void *memcpy(void *dst, const void *src, size_t n);
void *calloc(size_t nmemb, size_t size);
void *malloc(size_t size);

// `assert` then `assume`
#define __KANI_assert(cond, msg)            \
    do {                                    \
        __CPROVER_bool __KANI_temp = (cond);          \
        __CPROVER_assert(__KANI_temp, msg); \
        __CPROVER_assume(__KANI_temp);      \
    } while (0)

// Check that the input is either a power of 2, or 0. Algorithm from Hackers Delight.
__CPROVER_bool __KANI_is_nonzero_power_of_two(size_t i) { return (i != 0) && (i & (i - 1)) == 0; }

// The alignment of each allocation that `__rust_alloc`, `__rust_alloc_zeroed` and
// `__rust_realloc` return is kept in CBMC's shadow memory, on the allocation's first byte, as the
// base-2 logarithm of the alignment plus one. Memory allocated in any other way has 0 there and is
// not checked. See https://github.com/model-checking/kani/issues/1168.

// Declare the shadow-memory field. CBMC reads the declaration from the program without executing
// it, so it is on a path that no execution takes. Each function that uses the field declares it,
// since the program may contain either one without the other.
#define __KANI_DECLARE_ALLOC_ALIGN()                                       \
    do {                                                                   \
        __CPROVER_bool __KANI_declare; /* nondeterministic */              \
        if (__KANI_declare) {                                              \
            __CPROVER_assume(0);                                           \
            __CPROVER_field_decl_global("kani_alloc_align", ( uint8_t )0); \
        }                                                                  \
    } while (0)

void __KANI_set_alloc_align(uint8_t *ptr, size_t align)
{
    __KANI_DECLARE_ALLOC_ALIGN();
    __CPROVER_set_field(ptr, "kani_alloc_align", ( uint8_t )(__builtin_ctzl(align) + 1));
}

// Whether `ptr`, if it points to an allocation that records its alignment, was allocated with
// alignment `align`.
__CPROVER_bool __KANI_has_alloc_align(uint8_t *ptr, size_t align)
{
    __KANI_DECLARE_ALLOC_ALIGN();
    // Only heap objects record an alignment. `free` reports the other pointers, which reading the
    // shadow memory would report again as invalid dereferences.
    if (ptr == 0 || !__CPROVER_DYNAMIC_OBJECT(ptr)) return 1;
    uint8_t recorded = __CPROVER_get_field(ptr, "kani_alloc_align");
    return recorded == 0 || recorded == ( uint8_t )(__builtin_ctzl(align) + 1);
}

// This is a C implementation of the __rust_alloc function.
// https://stdrs.dev/nightly/x86_64-unknown-linux-gnu/alloc/alloc/fn.__rust_alloc.html
// It has the following Rust signature:
//   `unsafe fn __rust_alloc(size: usize, align: usize) -> *mut u8`
// This low-level function is called by std::alloc:alloc, and its
// implementation is provided by the compiler backend, so we need to provide an
// implementation for it to prevent verification failure due to missing function
// definition.
// For safety, refer to the documentation of GlobalAlloc::alloc:
// https://doc.rust-lang.org/std/alloc/trait.GlobalAlloc.html#tymethod.alloc
uint8_t *__rust_alloc(size_t size, size_t align)
{
    __KANI_assert(size > 0, "__rust_alloc must be called with a size greater than 0");
    __KANI_assert(__KANI_is_nonzero_power_of_two(align), "Alignment is power of two");
    uint8_t *result = malloc(size);
    __KANI_set_alloc_align(result, align);
    return result;
}

// This is a C implementation of the __rust_alloc_zeroed function.
// https://stdrs.dev/nightly/x86_64-unknown-linux-gnu/alloc/alloc/fn.__rust_alloc_zeroed.html
// It has the following Rust signature:
//   unsafe fn __rust_alloc_zeroed(size: usize, align: usize) -> *mut u8
// This low-level function is called by std::alloc:alloc_zeroed, and its
// implementation is provided by the compiler backend, so we need to provide an
// implementation for it to prevent verification failure due to missing function
// definition.
// For safety, refer to the documentation of GlobalAlloc::alloc_zeroed:
// hhttps://doc.rust-lang.org/std/alloc/fn.alloc_zeroed.html
uint8_t *__rust_alloc_zeroed(size_t size, size_t align)
{
    __KANI_assert(size > 0, "__rust_alloc_zeroed must be called with a size greater than 0");
    __KANI_assert(__KANI_is_nonzero_power_of_two(align), "Alignment is power of two");
    uint8_t *result = calloc(1, size);
    __KANI_set_alloc_align(result, align);
    return result;
}

// This is a C implementation of the __rust_dealloc function.
// https://stdrs.dev/nightly/x86_64-unknown-linux-gnu/alloc/alloc/fn.__rust_dealloc.html
// It has the following Rust signature:
//   `unsafe fn __rust_dealloc(ptr: *mut u8, size: usize, align: usize)`
// This low-level function is called by std::alloc:dealloc, and its
// implementation is provided by the compiler backend, so we need to provide an
// implementation for it to prevent verification failure due to missing function
// definition.
// For safety, refer to the documentation of GlobalAlloc::dealloc:
// https://doc.rust-lang.org/std/alloc/trait.GlobalAlloc.html#tymethod.dealloc
void __rust_dealloc(uint8_t *ptr, size_t size, size_t align)
{
    __KANI_assert(__KANI_is_nonzero_power_of_two(align), "Alignment is power of two");

    __KANI_assert(__CPROVER_OBJECT_SIZE(ptr) == size,
                  "rust_dealloc must be called on an object whose allocated size matches its layout");
    __KANI_assert(__KANI_has_alloc_align(ptr, align),
                  "rust_dealloc must be called with the alignment the memory was allocated with");
    free(ptr);
}

// This is a C implementation of the __rust_realloc function that has the following signature:
//     fn __rust_realloc(ptr: *mut u8, old_size: usize, align: usize, new_size: usize) -> *mut u8;
// This low-level function is called by std::alloc:realloc, and its
// implementation is provided by the compiler backend, so we need to provide an
// implementation for it to prevent verification failure due to missing function
// definition.
// For safety, refer to the documentation of GlobalAlloc::realloc:
// https://doc.rust-lang.org/std/alloc/trait.GlobalAlloc.html#method.realloc
uint8_t *__rust_realloc(uint8_t *ptr, size_t old_size, size_t align, size_t new_size)
{
    // Passing a NULL pointer is undefined behavior
    __KANI_assert(ptr != 0, "rust_realloc must be called with a non-null pointer");

    // Passing a new_size of 0 is undefined behavior
    __KANI_assert(new_size > 0, "rust_realloc must be called with a size greater than 0");

    __KANI_assert(__KANI_is_nonzero_power_of_two(align), "Alignment is power of two");

    // The layout passed to realloc must be the one the memory was allocated with.
    __KANI_assert(__CPROVER_OBJECT_SIZE(ptr) == old_size,
                  "rust_realloc must be called on an object whose allocated size matches its layout");
    __KANI_assert(__KANI_has_alloc_align(ptr, align),
                  "rust_realloc must be called with the alignment the memory was allocated with");

    uint8_t *result = malloc(new_size);
    if (result) {
        __KANI_set_alloc_align(result, align);
        size_t bytes_to_copy = new_size < old_size ? new_size : old_size;
        memcpy(result, ptr, bytes_to_copy);
        free(ptr);
    }

    return result;
}

// Function required by the linker, see https://github.com/rust-lang/rust/pull/141061
void __rust_no_alloc_shim_is_unstable_v2(void) {}
