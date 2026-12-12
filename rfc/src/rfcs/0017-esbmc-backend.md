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
- **Invocation.** A new `call_esbmc.rs` runs `esbmc --binary <harness>.out`. It passes `--force-malloc-success` to match Kani's `--no-malloc-may-fail`, and maps `--unwind`, unwinding checks, the harness timeout and the SMT solver. It does not pass `--function`, and does not let `--esbmc-args` add it: that would skip `__CPROVER_initialize`, leaving every `static` uninitialized.
- **Results.** ESBMC's verdict is mapped onto `VerificationResult`. Success requires both a zero exit status and a final success verdict; matching the verdict text anywhere in the output is not enough. Every other run (crash, timeout, unreadable construct) becomes a failure. Until the driver reads ESBMC's property table, assertion reachability checks are turned off under `-Z esbmc`, since they would otherwise show up as failures.
- **Version check.** `kani-dependencies` gains `ESBMC_VERSION`, and the driver compares it against `esbmc --version` before running.

Corner cases:

- Kani leaves some checks to the checker, for example the zero check on `ctlz_nonzero`. ESBMC must add the same checks, or those harnesses pass when they should fail (see Open questions). The minimum ESBMC version must include these checks.
- The proof-of-concept results include a dangling read that CBMC reports and ESBMC misses. Until ESBMC detects it, a success under `-Z esbmc` is weaker than one under CBMC for this class of bug.
- Kani stubs undefined functions with an "unreachable" assertion. That stub also replaces libm functions ESBMC could model itself, such as `ceil` and `fmax`, so the stub needs an exception list under `-Z esbmc`.

## Rationale and alternatives

**Why reuse Kani's goto binary?** ESBMC already reads CBMC goto binaries, so Kani emits nothing new. A standalone "ESBMC for Rust" would redo the MIR translation, and the two tools would no longer verify the same model.

**Is it ready?** On Kani's `tests/kani`, ESBMC 8.8 agrees with CBMC on 405 of the 544 test files CBMC passes. Most of the rest are constructs ESBMC does not read yet (atomics, SIMD) and libm functions it does not model. On the 1,888 [verify-rust-std](https://github.com/model-checking/verify-rust-std) harnesses it agrees on 1,792 and contradicts Kani on none ([write-up](https://ssvlab.github.io/lucasccordeiro/blog/2026/verifying-rust-std-with-esbmc/)). It is slower on most small harnesses, mainly from a fixed startup cost of about 0.2 s, and much slower on pointer-heavy `slice` code. Full results are in the PR description.

**Who maintains it?** The ESBMC developers. `kani-dependencies` declares a minimum ESBMC version, a nightly non-blocking Kani job runs `tests/kani` under `-Z esbmc`, and ESBMC's CI runs Kani's binaries on every ESBMC change. No Kani change is blocked on the backend.

**Why not bundle ESBMC?** That would commit Kani to building and shipping a second large C++ tool. Requiring it on `PATH` is enough while the feature is unstable.

**Impact of not doing this.** Kani stays single-engine, and bugs CBMC and Kani get wrong together stay invisible.

## Open questions

- **Should Kani emit the checks it now leaves to CBMC?** For example, the zero check on `ctlz_nonzero` exists only because CBMC adds it. Emitting it as an explicit assertion would make the goto binary checker-independent, at the cost of a codegen change.
- **Should k-induction be the default when a harness has no unwinding bound?** At each k, ESBMC's k-induction checks the base case and the forward condition, the same checks as incremental BMC. On top of that it tries an inductive step, which can prove loops with no bound, but costs extra solver calls on harnesses that don't need it. Is that cost acceptable by default?


## Out of scope / Future Improvements

- Property table, counterexamples and `--concrete-playback`.
- `#[kani::should_panic]`, `kani::cover!` and function contracts.
- `--coverage` and `modifies` clauses.
- Running both backends on one harness and combining the verdicts.
