#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

# A local, or the state of an `async fn`, too big for the target architecture used to crash the
# compiler while unwrapping its layout (https://github.com/model-checking/kani/issues/4840) or
# its ABI (https://github.com/model-checking/kani/issues/4842). Kani must report the error that
# rustc reports, also with `-Z uninit-checks`, whose instrumentation asks for the layouts of
# locals before codegen does.
#
# Both the crash and the fixed behavior fail with an error, so also fail with a distinct exit
# code if the compiler panicked.

status=0
for flags in "" "-Z uninit-checks"; do
    for file in local.rs async_fn.rs; do
        echo "== ${file} ${flags}"
        output=$(RUSTFLAGS="--edition 2021" kani autoharness -Z autoharness ${flags} \
            --output-format=regular ${file} 2>&1)
        status=$?
        echo "${output}"
        if echo "${output}" | grep -qE "panicked at|internal compiler error|Kani unexpectedly panicked"; then
            echo "FAILURE: kani-compiler panicked instead of reporting the error"
            exit 2
        fi
        # The runs report the same error, so check each of them here.
        if ! echo "${output}" | grep -q "are too big for the target architecture"; then
            echo "FAILURE: kani did not report the type that is too big"
            exit 3
        fi
    done
done
exit ${status}
