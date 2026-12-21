#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

# CBMC on the binaries `--only-instrument` writes must give Kani's verdicts, including the
# `modifies` violation that only the contract instrumentation detects. The harnesses need none
# of the options Kani passes to CBMC, and reachability checks are off because Kani, not CBMC,
# interprets them.
set -eu
trap 'rm -f ./*.instrumented.out' EXIT

# CBMC reports a satisfied cover as a FAILURE, which Kani reads as SATISFIED. A contract check
# covers that an execution reaches the check and satisfies the precondition, so, as for Kani,
# only the other properties decide the verdict.
verdict() {
    local results
    results=$(cbmc "$1" 2>&1 | grep -E '^\[[^]]*\] .*: (SUCCESS|FAILURE)$')
    [ -n "$results" ] || { echo "error: no CBMC results for $1"; return; }
    if grep -vE '^\[[^]]*\.cover\.[0-9]+\]' <<< "$results" | grep -q ': FAILURE$'; then
        echo "VERIFICATION FAILED"
    else
        echo "VERIFICATION SUCCESSFUL"
    fi
}

out=$(kani contracts.rs -Z unstable-options -Z function-contracts --only-instrument \
    --no-assertion-reach-checks)
echo "$out"
if grep -q VERIFICATION <<< "$out"; then
    echo "error: --only-instrument ran CBMC"
    exit 1
fi

for harness in check_increment check_increment_and_reset; do
    file=$(sed -n "s/^Instrumented ${harness}: //p" <<< "$out")
    [ -f "$file" ] || { echo "error: no instrumented binary for ${harness}"; exit 1; }
    echo "${harness}: $(verdict "$file")"
done
rm -f ./*.instrumented.out

# A --harness filter that only automatic harnesses survive must fail, as in verification.
if out=$(kani autoharness -Z autoharness -Z unstable-options -Z function-contracts \
    --only-instrument contracts.rs --harness nomatch 2>&1); then
    echo "error: autoharness --harness nomatch succeeded"
    exit 1
fi
grep -q "Failed to match the following harness(es):" <<< "$out" || { echo "$out"; exit 1; }
if grep -q '^Instrumented ' <<< "$out"; then
    echo "error: instrumented despite no match"
    exit 1
fi

# A goto-instrument failure must not leave a partly instrumented binary behind.
shim=$(mktemp -d)
printf '#!/usr/bin/env bash\nfor a in "$@"; do [ "$a" = --dfcc ] && exit 1; done\nexec %q "$@"\n' \
    "$(command -v goto-instrument)" > "$shim/goto-instrument"
chmod +x "$shim/goto-instrument"
if out=$(PATH="$shim:$PATH" kani contracts.rs -Z unstable-options -Z function-contracts \
    --only-instrument 2>&1); then
    echo "error: goto-instrument failure not reported"
    exit 1
fi
rm -rf "$shim"
grep -q "goto-instrument exited with status" <<< "$out" || { echo "$out"; exit 1; }
if compgen -G './*.instrumented.out' > /dev/null; then
    echo "error: partly instrumented binary left behind"
    exit 1
fi
echo "failure cases ok"
