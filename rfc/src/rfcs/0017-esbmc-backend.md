- **Feature Name:** ESBMC backend (`esbmc`)
- **Feature Request Issue:** [#4773](https://github.com/model-checking/kani/issues/4773)
- **RFC PR:** [#5246](https://github.com/model-checking/kani/pull/5246)
- **Status:** Under Review
- **Version:** 0
- **Proof-of-concept:** [rafaelsamenezes/kani, branch `esbmc-backend-mvp`](https://github.com/rafaelsamenezes/kani/tree/esbmc-backend-mvp)

-------------------

## Summary

Allow Kani to hand the goto binary it already produces to [ESBMC](https://github.com/esbmc/esbmc) instead of CBMC, behind `-Z esbmc`.

## User Impact

Every Kani verdict today relies on CBMC being right. A second, independently developed checker reading the same goto binary gives users:

1. **A second opinion.** ESBMC has a different symbolic execution engine, memory model and SMT encoding, so a harness one tool cannot finish may be tractable for the other.
2. **Differential testing.** Since both tools verify the same model, a disagreement points to a bug in one of them, or to an assumption one of them makes.
3. **Unbounded proofs.** ESBMC verifies Kani binaries by k-induction by default, so a loop can be proved for every iteration count instead of up to an unwinding bound.

The two tools already disagree on one class of programs. CBMC fixes where objects sit in memory, while ESBMC leaves placement open. So for this harness, which asserts something Rust does not guarantee, Kani with CBMC reports `SUCCESSFUL` and `-Z esbmc` reports `FAILED`:

```rust
#[kani::proof]
fn box_is_page_aligned() {
    let b = Box::new(0u8);
    assert!((&*b as *const u8 as usize) % 4096 == 0);
}
```

The downsides: there is a second engine to keep working, and the first version reports only a verdict per harness, without a property table, counterexamples, coverage or concrete playback.

## User Experience

```
kani main.rs -Z esbmc
cargo kani -Z esbmc
```

`esbmc` must be on `PATH`, at or above the minimum version Kani declares. Kani does not bundle it. If it is missing or too old, Kani fails rather than falling back to CBMC.

Output looks as it does today, except that only the overall verdict per harness is reported; ESBMC's own output is printed above it.

```
VERIFICATION:- FAILED
Verification failed for - main
```

Harnesses with an unwinding bound (`#[kani::unwind]`, `--default-unwind`) are checked up to that bound, as with CBMC. Harnesses without one are checked by k-induction. A bound of zero is rejected, since the two tools need not read it the same way.

A harness succeeds only if ESBMC exits normally and its final verdict is success. Anything else (timeout, crash, a construct ESBMC cannot read) is reported as a failure.

The solver is chosen as with CBMC: `--solver` takes precedence over `#[kani::solver]`. Only `bitwuzla`, `z3` and `cvc5` are accepted from either, and a harness with neither uses ESBMC's default.

`--esbmc-args` passes extra options to ESBMC. Options that change the entry point (`--function`) or weaken what Kani asked for (the checks performed or the unwinding bound) are rejected.

The following options are rejected with `-Z esbmc`: `--cbmc-args`, `-Z lean`, `-Z loop-contracts`, `--concrete-playback`, `--coverage`, `--extra-pointer-checks`, `--sarif` and `--export-json`.

A verdict alone is not enough for some harnesses, so the first version reports them as failures, with a message saying they are unsupported:

- `#[kani::should_panic]`: Kani must tell an expected panic from any other failure.
- `kani::cover!`: Kani must report whether each cover property is satisfied.
- `#[kani::proof_for_contract]` and `#[kani::stub_verified]`: ESBMC does not enforce `modifies` clauses, so a contract could be proved for a function that writes outside its write set and then assumed by its callers.

## Software Design

Only `kani-driver` changes. `kani-compiler` and the goto binary it emits are untouched, so both backends verify the same model.

- **Flag and options.** A new `UnstableFeature::Esbmc` and an `--esbmc-args` pass-through. `args::validate` rejects the options listed in User Experience, so none of them is silently ignored. Unsupported harnesses and solver attributes are checked per harness.
- **Instrumentation.** The `goto-instrument` passes are shared with the CBMC path, except `--add-library`. ESBMC supplies its own models for the C library and CPROVER built-ins, and CBMC's library uses constructs ESBMC does not read.
- **Invocation.** A new `call_esbmc.rs` runs `esbmc --binary <harness>.out`. It sets each ESBMC check individually (see Soundness) and never passes `--no-standard-checks`. It passes `--force-malloc-success` to match Kani's `--no-malloc-may-fail`, and maps `--unwind`, unwinding checks, the harness timeout and the SMT solver. It does not pass `--function`, and does not let `--esbmc-args` add it: that would skip `__CPROVER_initialize`, leaving every `static` uninitialized.
- **Results.** ESBMC's verdict is mapped onto `VerificationResult`. Success requires both a zero exit status and a final success verdict; matching the verdict text anywhere in the output is not enough. Every other run (crash, timeout, unreadable construct) becomes a failure. Until the driver reads ESBMC's property table, assertion reachability checks are turned off under `-Z esbmc`, since they would otherwise show up as failures.
- **Version check.** `kani-dependencies` gains `ESBMC_VERSION`, and the driver compares it against `esbmc --version` before running.

Corner cases:

- **The three missed bugs block the feature.** The proof of concept passes `Intrinsics/Count/ctlz_nonzero_panic.rs`, `Intrinsics/Count/cttz_nonzero_panic.rs` and `Slice/empty_slice_fail.rs` because its driver passes `--no-standard-checks`, which turns off the bounds, pointer and division-by-zero checks CBMC keeps on. With them on, ESBMC ([esbmc/esbmc@a4b9b2f3ee](https://github.com/esbmc/esbmc/commit/a4b9b2f3ee)) fails all three on the same line and check as CBMC 6.11.0. The clz/ctz check landed after ESBMC 8.8 ([esbmc/esbmc#11335](https://github.com/esbmc/esbmc/pull/11335)), so it sets the minimum version. `-Z esbmc` is enabled only once all three fail, and they stay in the nightly job.
- Kani stubs undefined functions with an "unreachable" assertion. That stub also replaces libm functions ESBMC could model itself, such as `ceil` and `fmax`, so the stub needs an exception list under `-Z esbmc`. A function is exempted only if ESBMC models it; otherwise it keeps the stub.

## Soundness

Today a Kani proof trusts CBMC as a whole. With two checkers on one goto binary, each disagreement exposes a checker bug or semantics Kani relies on but never wrote down. This RFC makes those explicit, under the [Soundness milestone](https://github.com/model-checking/kani/milestone/8) and the GOTO specification tasks ([#2071](https://github.com/model-checking/kani/issues/2071), [#2072](https://github.com/model-checking/kani/issues/2072), [#2075](https://github.com/model-checking/kani/issues/2075), [#2077](https://github.com/model-checking/kani/issues/2077), [#2078](https://github.com/model-checking/kani/issues/2078), [#2083](https://github.com/model-checking/kani/issues/2083)).

**Checks Kani leaves to the checker** (Kani 0.68.0, CBMC 6.11.0, default checks):

| Check | CBMC, with Kani's flags | ESBMC | Proof of concept |
|---|---|---|---|
| Bounds, including `ctlz`/`cttz` of zero | on; off with memory-safety checks off | default; `--no-bounds-check` | off |
| Pointer dereference | on; off with memory-safety checks off | default; `--no-pointer-check` | off |
| Integer division by zero | on; off with overflow checks off | default; `--no-div-by-zero-check` | off |
| NaN | `--nan-check` with overflow checks on | `--nan-check` | missing |
| C library model assertions | kept | kept; `--no-library-assertions` drops them | dropped |
| Unwinding assertions | on; off with unwinding checks off | default; `--no-unwinding-assertions` | mapped |
| `malloc` failure | `--no-malloc-may-fail` | `--force-malloc-success` | mapped |

Kani turns off CBMC's signed-overflow, undefined-shift and pointer-primitive checks; ESBMC's equivalents are off by default. The driver also passes `--no-align-check` (Kani emits its own) and `--no-pointer-relation-check` (comparing unrelated pointers is defined in Rust). Both paths share every `goto-instrument` pass except `--add-library`.

Longer term, Kani should emit these checks in the goto binary, so no checker's defaults decide what a proof covers. The value checks (clz/ctz, division by zero, NaN) can move first; pointer validity belongs in the GOTO semantics document.

**Agreement** means the same verdict at the same unwinding bound and, once the driver reads ESBMC's property table, the same failed checks by location and kind.

**Disagreements** are soundness issues. Each class is filed against the component at fault (Kani's codegen, the shared `goto-instrument` passes, the C and libm models, the goto format and built-ins such as `__CPROVER_r_ok` ([#302](https://github.com/model-checking/kani/issues/302), [#1111](https://github.com/model-checking/kani/issues/1111)), CBMC or ESBMC) and linked to the Soundness milestone. Object placement is one class: `box_is_page_aligned`, [#5250](https://github.com/model-checking/kani/issues/5250), [#5129](https://github.com/model-checking/kani/issues/5129). The nightly `-Z esbmc` job reports them per harness.

## Rationale and alternatives

**Why reuse Kani's goto binary?** ESBMC already reads CBMC goto binaries, so Kani emits nothing new. A standalone "ESBMC for Rust" would redo the MIR translation, and the two tools would no longer verify the same model.

**Is it ready?** On Kani's `tests/kani`, the proof of concept (Kani 0.67.0, CBMC 6.8.0, ESBMC 8.8.0, `--no-standard-checks`) agrees with CBMC on 405 of the 544 test files CBMC passes. Most of the rest are constructs ESBMC does not read yet (atomics, SIMD) and libm functions it does not model. These numbers will be refreshed on Kani 0.68.0 (CBMC 6.11.0) with the per-check mapping. On the 1,888 [verify-rust-std](https://github.com/model-checking/verify-rust-std) harnesses it agrees on 1,792 and contradicts Kani on none ([write-up](https://ssvlab.github.io/lucasccordeiro/blog/2026/verifying-rust-std-with-esbmc/)). It is slower on most small harnesses, mainly from a fixed startup cost of about 0.2 s, and much slower on pointer-heavy `slice` code. Full results are in the PR description.

**Who maintains it?** The ESBMC developers. `kani-dependencies` declares a minimum ESBMC version, a nightly non-blocking Kani job runs `tests/kani` under `-Z esbmc`, and ESBMC's CI runs Kani's binaries on every ESBMC change. No Kani change is blocked on the backend.

**Why not bundle ESBMC?** That would commit Kani to building and shipping a second large C++ tool. Requiring it on `PATH` is enough while the feature is unstable.

**Impact of not doing this.** Kani stays single-engine, and bugs CBMC and Kani get wrong together stay invisible.

## Open questions

- **Should k-induction be the default when a harness has no unwinding bound?** At each k, ESBMC's k-induction checks the base case and the forward condition, the same checks as incremental BMC. On top of that it tries an inductive step, which can prove loops with no bound, but costs extra solver calls on harnesses that don't need it. Is that cost acceptable by default?


## Out of scope / Future Improvements

- Property table, counterexamples and `--concrete-playback`.
- `#[kani::should_panic]`, `kani::cover!` and function contracts.
- `--coverage` and `modifies` clauses.
- Running both backends on one harness and combining the verdicts.
