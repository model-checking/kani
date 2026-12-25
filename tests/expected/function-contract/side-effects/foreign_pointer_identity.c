// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
#include <stdint.h>

uint32_t kani_identity_c_inc(uint32_t x) { return x + 1; }

void *kani_identity_c_inc_ptr(void) { return (void *)&kani_identity_c_inc; }
