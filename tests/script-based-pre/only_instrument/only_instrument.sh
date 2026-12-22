#!/usr/bin/env bash
# Copyright Kani Contributors
# SPDX-License-Identifier: Apache-2.0 OR MIT

# CBMC on the binaries `--only-instrument` writes, run with the command recorded beside each,
# must give Kani's verdicts, including the `modifies` violation that only the contract
# instrumentation detects. Reachability checks are off because Kani, not CBMC, interprets them.
set -eu
trap 'rm -f ./*.instrumented.out ./*.instrumented.cbmc.json' EXIT

# CBMC reports a satisfied cover as a FAILURE, which Kani reads as SATISFIED. A contract check
# covers that an execution reaches the check and satisfies the precondition, so, as for Kani,
# only the other properties decide the verdict. The arguments are the CBMC command to run.
verdict() {
    local results
    results=$("$@" 2>&1 | grep -E '^\[[^]]*\] .*: (SUCCESS|FAILURE)$')
    [ -n "$results" ] || { echo "error: no CBMC results from $*"; return; }
    if grep -vE '^\[[^]]*\.cover\.[0-9]+\]' <<< "$results" | grep -q ': FAILURE$'; then
        echo "VERIFICATION FAILED"
    else
        echo "VERIFICATION SUCCESSFUL"
    fi
}

# --harness-timeout only checks that the timeout is recorded: the script runs CBMC itself.
out=$(kani contracts.rs -Z unstable-options -Z function-contracts --only-instrument \
    --no-assertion-reach-checks --harness-timeout 2m)
echo "$out"
if grep -q VERIFICATION <<< "$out"; then
    echo "error: --only-instrument ran CBMC"
    exit 1
fi

# Prints a field of a recorded CBMC command file, one list item per line.
field() {
    python3 -I -c 'import json, sys
value = json.load(open(sys.argv[1]))[sys.argv[2]]
print(*(value if isinstance(value, list) else [value]), sep="\n")' "$1" "$2"
}

for harness in check_increment check_increment_and_reset check_loop; do
    file=$(sed -n "s/^Instrumented ${harness}: //p" <<< "$out")
    [ -f "$file" ] || { echo "error: no instrumented binary for ${harness}"; exit 1; }
    command_file=${file%.out}.cbmc.json
    [ -f "$command_file" ] || { echo "error: no CBMC command for ${harness}"; exit 1; }
    command=()
    while IFS= read -r arg; do command+=("$arg"); done < <(field "$command_file" command)
    if [ "$harness" = check_loop ]; then
        for i in "${!command[@]}"; do
            [ "${command[i]}" != --unwind ] || echo "${harness} unwind: ${command[i + 1]};"
        done
        echo "${harness} timeout: $(field "$command_file" timeout_secs)s"
    fi
    echo "${harness}: $(verdict "${command[@]}")"
done

# A failed write of the CBMC command must not leave the binary behind either.
file=$(sed -n "s/^Instrumented check_increment: //p" <<< "$out")
rm -f "$file" "${file%.out}.cbmc.json"
mkdir "${file%.out}.cbmc.json"
if kani contracts.rs -Z unstable-options -Z function-contracts --only-instrument \
    --harness check_increment --exact > /dev/null 2>&1; then
    echo "error: failed CBMC command write not reported"
    exit 1
fi
[ ! -e "$file" ] || { echo "error: binary left behind after a failed write"; exit 1; }
rmdir "${file%.out}.cbmc.json"
# check_increment_and_reset's files stay, so the failure case below shows stale files go too.
rm -f ./*check_loop.instrumented.*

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

# A goto-instrument failure must not leave a partly instrumented binary behind. Only the contract
# harnesses run: check_loop needs no --dfcc, so the shim would not stop it.
shim=$(mktemp -d)
printf '#!/usr/bin/env bash\nfor a in "$@"; do [ "$a" = --dfcc ] && exit 1; done\nexec %q "$@"\n' \
    "$(command -v goto-instrument)" > "$shim/goto-instrument"
chmod +x "$shim/goto-instrument"
if out=$(PATH="$shim:$PATH" kani contracts.rs -Z unstable-options -Z function-contracts \
    --only-instrument --harness check_increment 2>&1); then
    echo "error: goto-instrument failure not reported"
    exit 1
fi
rm -rf "$shim"
grep -q "goto-instrument exited with status" <<< "$out" || { echo "$out"; exit 1; }
if compgen -G './*.instrumented.*' > /dev/null; then
    echo "error: instrumented files left behind"
    exit 1
fi
echo "failure cases ok"
