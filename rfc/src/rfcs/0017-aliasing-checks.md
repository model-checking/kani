- **Feature Name:** Aliasing checks (`aliasing-checks`)
- **Feature Request Issue:** [#314](https://github.com/model-checking/kani/issues/314)
- **RFC PR:** [#5111](https://github.com/model-checking/kani/pull/5111)
- **Status:** Under Review
- **Version:** 0
- **Proof-of-concept:** branch [`aliasing-core`](https://github.com/feliperodri/kani/tree/aliasing-core); first PR [#5120](https://github.com/model-checking/kani/pull/5120) (draft)

-------------------

## Summary

A new check, `-Z aliasing-checks`, reports memory accesses that break Rust's aliasing rules, as
defined by Tree Borrows, the aliasing model Miri implements. A harness that verifies with the
check enabled has no execution that violates those rules. Where the check cannot follow a
pointer, it reports a failure, never a success.

## User Impact

Kani's main audience writes or audits `unsafe` code, and today Kani misses a whole class of
undefined behavior there. Code that writes through a `*mut T` while a `&T` to the same memory is
alive, or uses a reference after another path invalidated it, verifies today, even though it is
undefined behavior. The compiler optimizes based on these rules, so such code can miscompile.
Miri finds these bugs, but only on the inputs a test runs. Kani can check them for all inputs a
harness covers.

What users get:
- the aliasing rules checked on every execution a harness covers, alongside Kani's existing
  memory-safety checks;
- harnesses that already exist, such as those of the verify-rust-std challenges, check aliasing
  with one extra flag;
- a check that never reports success for an access it could not follow. It gives up instead,
  with a message that says so;
- loops with loop contracts checked for every iteration, not only up to an unwinding bound.

The downsides:
- **Cost:** the checks are expensive, and some harnesses run out of memory or time with them.
- **Inconclusive results:** many programs can't be checked yet: more than a fifth of the
  regression programs and more than a quarter of the verify-rust-std challenge harnesses we ran.
  Common causes are pointers whose origin the checks lose, shared references to unsized values
  such as `&dyn Trait`, and calls that a function contract replaces. These results fail with their
  own message, so users must read it to tell them from bugs.
- **Only Tree Borrows:** the rules are Tree Borrows'. Programs that only Stacked Borrows rejects
  pass. Rust has not adopted an official aliasing model, and a future official model may differ
  from both.

## User Experience

The check is enabled with `-Z aliasing-checks`, for `kani`, `cargo kani`, `kani verify-std` and
`autoharness`, and can be combined with `-Z uninit-checks` and `-Z valid-value-checks`. There are
no library API or attribute changes. Existing harnesses work as they are, including those with
loop contracts and `proof_for_contract`: users don't write anything about tags or permissions in
invariants, `requires`, `ensures` or `modifies`.

```rust
#[kani::proof]
fn check() {
    let mut x = 0;
    let p = &mut x as *mut i32;
    let r = unsafe { &mut *p };
    unsafe { *p = 1 }; // The write through `p` invalidates `r`...
    *r = 2;            // ...so writing through `r` is undefined behavior.
}
```

```
Failed Checks: Undefined Behavior: memory accessed through a reference or pointer whose borrow was invalidated by a conflicting access (aliasing checks)
```

Each kind of violation has its own message, ending with "(aliasing checks)": an access through an
invalidated reference or pointer; a write through a pointer with only read permission (from a
shared reference, or from a mutable reference frozen by a later read); an access that breaks the
protector of a reference argument of a running function, or of a place passed to it in place;
deallocating memory such an argument points to; and an access through a pointer created from an
integer that no exposed pointer allows.

When the check cannot decide an access, it fails with a message that starts with "Kani's aliasing
checks" and says what it could not follow, most often:

```
Failed Checks: Kani's aliasing checks do not know which reference this pointer was derived from, so they cannot check this access
```

This result is inconclusive: it is not a proof of undefined behavior. It is reported as a failure,
and the execution stops there, so that a successful verification never depends on an access the
check skipped.

Like `-Z uninit-checks`, the check tracks the state of one byte of memory per execution, chosen
nondeterministically, so if any byte is accessed against the rules, some execution tracks it and
the check fails. The trace shows that execution.

## Software Design

**Instrumentation** (`kani-compiler`, a new MIR transformation pass,
`kani_middle/transform/check_aliasing.rs`). Every reference the program creates gets a *tag*,
held as a byte (see "The monitor") in a ghost local next to the pointer, or next to each pointer in
a local aggregate. Raw pointers keep their parent's tag. The pass inserts calls to a library model
for:
- every memory access (reads, writes, and the memory intrinsics);
- every retag (below);
- function entry and return (reference arguments, and the places passed in place, are protected
  while the function runs);
- deallocation, which is also a write access;
- exposing a pointer's address, and creating a pointer from an integer.

Direct reads and writes of a local whose address the program never takes are not checked, since
no pointer reaches it, except after a drop whose glue may keep a pointer to it (a `Drop` impl
outside the standard library, or a drop through a trait object): from there on, they are checked
too.

Tags travel across calls through a small buffer, up to 8 pointers in the arguments and 4 in the
returned value, keyed by the callee: the function for a direct call, the trait method for a call
through `dyn`, and, for a call through a function pointer, the function's address and a key of
the pointer type's signature. If that signature differs from the function's in more than
lifetimes, `unsafe` and the kind of each pointer (a reference, raw pointer or `Box` may stand for
another whose pointee has the same kind of metadata), as a transmuted function pointer's can, the
callee's pointers get the unknown tag; so do those of a shim called through a function pointer,
such as a closure coerced to one. The result of `black_box` is retagged like a copy with a retag,
which is how Miri evaluates it.

Calls to the C functions that CBMC models (`memcpy`, `memmove`, `memset`, `memcmp`, `bcmp`,
`strlen`) are checked as the accesses they perform, and calls to Rust's allocator as allocations
and deallocations. A call to any other foreign function, or to a foreign function through a
function pointer, fails as unsupported.

**Retags.** The checks retag where Miri retags:
- creating a reference gives it a new tag, a child of the tag of the pointer it goes through,
  after a read through that tag (outside `UnsafeCell` bytes for a shared reference);
- at function entry, every reference and `Box` in the arguments, inside aggregates too, gets a new
  tag, protected until the function returns: strongly for references, weakly for `Box`es;
- at a call, each place the caller passes in place (a `move` argument in memory, and the return
  place) gets a new tag with a strong protector for the whole call, as in Miri, so that any other
  access to it during the call is undefined behavior. Calling a `Box<dyn FnOnce()>` passes the
  closure's environment this way;
- so do the references and `Box`es of every value that Miri validates under its default retag
  mode, without a protector: copies with a retag, aggregates, repeats, transmutes, unsizing and
  subtyping casts, reborrow rvalues, typed swaps (`mem::swap`), and the returned value, before
  the function's protectors end.

Only a `Box` with the global allocator is retagged (`Ty::is_box_global`, the test Miri uses); the
pointer of any other `Box` keeps its tag, like a raw pointer. A retag the checks cannot perform
fails as unsupported where Miri performs it: a reference or `Box` more than 8 levels deep in a
value, after its first 16 pointers, inside a slice or trait object passed by value, or past the 8
argument pointers of a call; and a transmute whose source holds references or `Box`es that the
checks cannot match with the destination's pointers.

**Tags of pointers in memory** (*shadow tags*). When a pointer is stored in memory, its tag is
stored in CBMC's shadow memory, and it is read back when the pointer is loaded. Other writes
forget the tags in the words they overwrite, and the memory intrinsics, which copy bytes without
their tags, forget the tags of the object they write. Writes the instrumentation can't see, by C
functions and by a loop contract's havoc, advance a generation counter that invalidates every
stored tag. A pointer loaded where no valid tag is stored gets the unknown tag.

**The monitor** (`library/kani_core`: `aliasing_watched.rs` and the
`kani_aliasing_watched_monitor_m!` macro). Tree Borrows decides each tag on its own: how a tag
reacts to an access depends only on its own permission and on whether the access comes from below
it. So a run breaks the rules exactly when it breaks them for some tag, and a monitor that follows
that tag reports it. For the tracked byte, the monitor follows a few tags in *slots*, each filled
by a nondeterministic choice when its tag is created and never changed after:
- `W`, any tag: the only slot whose violations are reported;
- `T`, a protected argument (a reference or `Box`): the end of a protector is an access whose kind
  depends on the protected tag's own permission, so its effect on `W` needs that permission;
- `k` exposure slots (3 by default, at most 4, set with `KANI_ALIASING_EXPOSE_SLOTS`), for tags
  the program exposes: an access through a pointer created from an integer depends on every
  exposed tag.

Some execution chooses the tag that breaks a rule, so every violation is reported by some
execution. For each slot the monitor keeps its ancestors among the slots, its Tree Borrows
permission (reserved, active, frozen or disabled, with the conflicted and interior-mutable
variants), its protector and whether it is exposed, as bit masks over the slots. Each step is a
few bitwise operations, which keeps symbolic execution cheap. A pointer's tag byte says which slots
are its ancestors or itself, and whether it is a slot's own reference or a shared reference to the
bytes of an `UnsafeCell` reborrowed from one. The monitor keeps no state for the tags no slot
holds, so the number of live references is not bounded.

Pointers created from integers follow Tree Borrows' wildcard rules over the exposed tags of the
tracked byte's allocation, and a reference created from one starts a tree of its own. An access
through such a pointer fails as unsupported when more tags of that allocation were exposed than
there are exposure slots, or when its result depends on the order in which Tree Borrows visits the
exposed tags. The monitor tells 13 such trees apart: a reference that would start a fourteenth
gets the unknown tag, and if it is protected, every access and protector end after it fails as
unsupported.

**Code that can only panic** is not checked: a standard-library function that never returns,
other than `exit` and `abort`, runs with the monitor off, and so do its callees, if a scan of
their bodies shows that every path through them ends at a failed property. These functions build
panic messages on the way to the panic. The execution fails there anyway, so skipping them can't
turn a failure into a success; it only hides undefined behavior inside panic formatting. The
shortcut is off where a panic need not be a failure, or where bodies are replaced:
`should_panic`, `--prove-safety-only`, `panics_if` and `panics_only_if`, stubs, `stub_verified`.

**The monitor is proved against Tree Borrows' rules.** The monitor's functions are plain Rust in
macros that a Verus crate (`library/kani_core/verus`) also expands, so the proof is about the code
Kani compiles. Verus 0.2026.10.04 verifies 2293 obligations with no errors, and 2303 with
`--cfg watched_annot`, which adds the completeness theorems for the mask code's own runs;
nothing is assumed or admitted. The specification is Tree Borrows' semantics at one location,
transcribed from Miri: the trees of tags of the allocation and of the references created from
pointers with exposed provenance. For the monitor Kani runs, with any number of exposure slots,
and with pointers created from integers, the theorems state:
- no false alarm: whatever tags the slots hold, at an event the specification accepts, the
  monitor reports no undefined behavior (it may fail closed);
- no missed failure: if the specification rejects an event, some choice of slots gives a run of
  the monitor that reports undefined behavior or fails closed at that event or before it.

The proof takes from the instrumentation, unproved, that calls nest, that only the entry retags of a
function's arguments and the caller's protections of the places a call passes in place protect, that
a protector ends only where its call returns, and the compiler's hint of which pointers may be
created from integers. Verus isn't needed to build or use Kani; #5120 adds a CI job that runs the
proof.

**Loop contracts.** CBMC checks a loop with a contract by running its first iteration from the
state where the loop starts, and then one arbitrary iteration: it havocs what the loop may write,
assumes the invariant, runs the body once and checks the invariant again. The code after the loop
is reached from the arbitrary iteration. The borrow state is part of the program state, so the
instrumentation must say which borrow states an arbitrary iteration can start from. Havocking it
completely would report spurious violations on every reference used after the loop. Keeping it as
at loop entry would be unsound: a reference that the first iteration invalidates would still look
valid in the second.

Tree Borrows permissions only move one way: along reserved, active, frozen, disabled, possibly
skipping steps but never back, while a tag's ancestors and protector don't change. So at the loop
head, the instrumentation havocs the monitor to any state where every slot filled on entry keeps
its tag, ancestors and protector, and has its entry permission or a later one. Every monitor
operation keeps this relation, so it holds after any number of iterations, with no annotation.

That relation alone loses precision: a reference the loop never uses would also be havocked to
"maybe disabled". The compiler refines it with what the loop does, from the loop's instructions
and a scan of the functions it calls:
- the loop's *roots*, the slots that are ancestors of every tag it accesses memory through, keep
  their permission (a reserved one may become active): every access of the loop is local to them;
- the slots that are ancestors of every tag it writes through stay valid if they were: only a
  foreign write disables a tag;
- a slot that no write of the loop can be local to stays reserved if it was, or becomes disabled:
  only a local write makes a tag active.

A tag counts only if its pointer may point into the tracked byte's allocation: when the checks
know a pointer with that tag at the head and it points into another allocation, no access through
the tag or its descendants reaches the byte.

The functions a loop calls access memory through the pointers the loop passes them, which count as
written through, and through the globals they name, which are roots of their own. A pointer a call
returns derives from these, unless the callee may reach memory the scan cannot name or loads a
pointer from memory: such a callee makes the allocation's root tag, the parent of every tag, a root
the loop may write through, so that the head keeps no slot valid. In a loop that calls a function
or drops a value, the pointers the loop stores in memory count as written through too: the head
forgets every tag stored in memory, so the code the loop runs can reach the tracked byte through a
stored pointer only if the iteration stored it.

This refinement is what lets a loop write through a reborrow of `&mut x` and the code use `x`
after the loop. The compiler's account is checked, not trusted: where each iteration ends, the
instrumentation checks that the iteration kept these three facts, and fails as unsupported if it
did not, so a wrong account costs precision, never soundness. A loop whose iterations can return
to the head without that check fails as unsupported too.

Tags created by earlier iterations are not kept: a slot that an earlier iteration filled is free
again at the head, the tag locals of pointers the loop assigns are set to the unknown tag there
(and added to the loop's write set), and every tag stored in memory is forgotten, so a reference
an earlier iteration created is inconclusive if used, never unchecked, as is one stored in memory
before the loop and read back after its head. The invariant itself is evaluated in *spec mode*:
monitor operations are no-ops while it runs, so reading through a reference in an invariant doesn't
change the borrow state.

Both iterations start from the slot choices made before the loop, and the head resets the exposure
slots that the first iteration filled or exposed. So after the head of a loop with a contract, an
exposure that the exposure slots cannot follow makes every later access through a pointer created
from an integer fail as unsupported.

The Verus proof shows that when the check at the end of an iteration passes, the state there is
one the head allows, and that Kani's check, as CBMC runs it, with each loop's first iteration
before the arbitrary one, catches every violation of the program's unrolled run, for several and
nested loops and any number of exposure slots, in runs without pointers created from integers. It
holds for any roots: the checks where each iteration ends decide what the head assumes from them,
so the compiler's roots are not trusted. The theorems take as given, unproved, that the havoc can
give the arbitrary iteration the values the unrolled run has at the head it stands for, and that
a loop's roots do not depend on the path: without exposure slots, that the arbitrary iteration's
roots agree with the first one's at the slots filled before the loop, and with them, that each
head computes the same roots on every path of the check.

**Function contracts.** `proof_for_contract` checks the function with the aliasing checks, as any
harness, and its `requires` and `ensures` clauses run in spec mode. A call that a contract
replaces (`stub_verified`, and the inner calls of a recursive function under
`proof_for_contract`) fails as unsupported, unless it runs inside a contract clause: a contract
describes the values a function reads and writes, not its Tree Borrows events (see "Rationale").

**CBMC dependency.** The feature needs two CBMC changes, both merged but not yet in a release
(Kani pins CBMC 6.11.0, which predates them), so it should merge only once Kani's CBMC pin moves
to a release that contains both:
- [diffblue/cbmc#9238](https://github.com/diffblue/cbmc/pull/9238) folds casts of integer
  pointer constants. Without it, values read from shadow memory stay symbolic, and many harnesses
  run out of memory; the tests that need it are in a `fixme` directory that CI skips.
- [diffblue/cbmc#9392](https://github.com/diffblue/cbmc/pull/9392), for loop contracts: to infer
  a loop's write set, CBMC inlines every call in the harness, now including the monitor, and can
  run out of memory. With the change, it uses a summary of what each monitor function writes.

**Small changes elsewhere:**
- `kani-driver` passes the flag through, compiles the user's crates at `-Zmir-opt-level=0` (MIR
  optimizations remove reborrows and copies that retag, on the strength of the rules the checks
  verify), and keeps CBMC's shadow-memory field declarations out of the bodies it generates for
  missing functions.
- `kani_metadata` gets the new unstable feature and, for each harness, the statics that hold the
  checks' state. Harnesses with contracts or loop contracts keep them out of CBMC's havoc of
  statics, and every `modifies` check lets the instrumentation write them.
- The uninit and valid-value instrumentation skip the aliasing monitor, and the aliasing
  instrumentation skips the memory initialization model, so that the checks can be combined.
- Quantifiers (`kani::forall!`, `kani::exists!`) work with the checks. Kani encodes a quantifier
  by its predicate's value, which the program never runs, so the predicate is evaluated from
  copies of it and of the functions it calls without the aliasing instrumentation; the program's
  own calls of those functions stay checked. A predicate that contains a loop stays unsupported,
  as it is without the checks.
- The proc macros change in two places: the loop-invariant closure is marked, so the pass doesn't
  instrument it, and the guard around a contract clause ends with the clause.
- With the checks, a `kanitool` attribute that no expansion of Kani's macros wrote is a compile
  error, and a call of the contract-clause guard that the contract macros did not write fails as
  unsupported, so a harness cannot turn the checks off with Kani's own markers. Code that copies
  the spans of Kani's macros can still forge them, as for Kani's other checks
  ([#5318](https://github.com/model-checking/kani/issues/5318)).

### Current results

The regression numbers are from the current branch, with CBMC 6.11.0 plus #9238 and #9392.

**Regression suite** (365 programs). Each is a Rust program with a `main`, graded by Miri's
verdict with Tree Borrows (`-Zmiri-tree-borrows`, nightly-2026-11-21): 229 have undefined
behavior and 136 don't. Kani verifies the same `main` with `-Z aliasing-checks`, an unwinding
bound of 10 and a timeout of 1,200 s.

| Source | Programs | Agree with Miri | Cannot check | Other failure |
|---|---|---|---|---|
| Miri's test suite | 257 | 212 | 43 | 2 |
| MiniRust's Tree Borrows tests | 45 | 40 | 5 | 0 |
| Small litmus programs | 8 | 8 | 0 | 0 |
| Programs that earlier versions of the checks verified wrongly | 55 | 22 | 33 | 0 |
| Total | 365 | 282 | 81 | 2 |

- No false negatives: Kani verifies none of the 229 programs with undefined behavior.
- No false positives: Kani reports an aliasing violation on none of the 136 programs without it.
- Of the 282 programs that agree, 172 fail: 137 with an aliasing violation and 35 with another
  of Kani's checks (invalid, misaligned, dangling or out-of-bounds pointers, double frees,
  overlapping copies). The other 110 verify. The 2 other failures are programs without undefined
  behavior that reach the unwinding bound.

The gaps behind the 81 "cannot check" results, in user terms (a program can hit more than one):

| Gap | Programs |
|---|---|
| Pointers of unknown origin: copied byte by byte or through integers, into a `static mut`, raw pointers to unsized values | 27 |
| `UnsafeCell` layout: a shared reference to an unsized value, to a single-variant enum that contains a cell, or with a cell past its first 64 bytes | 18 |
| References or `Box`es that the checks cannot retag: nested too deeply in a value, after too many pointers, or in a slice or trait object passed by value | 14 |
| Calls that a function contract replaces | 9 |
| Pointers created from integers, where the result depends on the order in which Tree Borrows visits the exposed pointers | 8 |
| Foreign functions, for example `malloc`, or `memcpy` called through a function pointer | 6 |
| Transmutes that the checks cannot match pointer by pointer, for example of a slice reference into an array of pointers | 5 |
| Others: pointer arithmetic outside an allocation, which Kani's model of `offset` does not support (3, not an aliasing gap); an `extern type` place of unknown size (1) | 4 |

**verify-rust-std challenges.** The challenges' existing harnesses on verify-rust-std
`f94155ef298`, with their CI flags, 900 s and 13 GB per CBMC run, and 30 GB for the harnesses
that ran out of memory, on the branch at `c156d5422`. CBMC also had the open shadow-memory fix
[diffblue/cbmc#9718](https://github.com/diffblue/cbmc/pull/9718). Kani's library now implements
`kani::Arbitrary` for `Duration`, `Saturating` and `Wrapping`, which verify-rust-std also does,
so these runs remove its copies (its `Duration` one becomes a function its harnesses call).
Challenge 26 (`Rc`, #582) is left out for now: its harnesses take about a day of CPU time.

| Challenge | Harnesses | Verified | Cannot check | Out of memory | Timeout |
|---|---|---|---|---|---|
| 6 (`NonNull`) | 96 | 42 | 52 | 0 | 2 |
| 9 (`Duration`) | 24 | 24 | 0 | 0 | 0 |
| 11 (floats and integers) | 102 | 102 | 0 | 0 | 0 |
| 13 (`CStr`) | 15 | 6 | 1 | 2 | 6 |
| 14 (numeric conversions) | 190 | 122 | 68 | 0 | 0 |
| All | 427 | 296 | 121 | 2 | 8 |

No harness reports an aliasing violation. Most "cannot check" results are shared references whose
`UnsafeCell` bytes the checks cannot locate (Ch6: 37; Ch14: all 68, in `should_panic` harnesses,
where the checks follow the expected panic) and pointers of unknown origin (Ch6: 15). "Out of
memory" includes one Ch13 harness whose contract instrumentation ran out of memory before CBMC
started. Since `c156d5422`, only Ch6 was rerun with these limits: with the changes to large
unions and to the contract instrumentation, its two timeouts fail as "cannot check" in seconds (42
verified, 54 cannot check). With the open goto-instrument fix
[diffblue/cbmc#9141](https://github.com/diffblue/cbmc/pull/9141), Ch13's `check_to_str` gets
through its contract instrumentation in 2.6 GB; CBMC then reports no aliasing violation and fails
as "cannot check" after 20 minutes and 23 GB, beyond the limits above. Its three "cannot check"
results are reads, after loops with contracts, of two references it stored in memory before them.

## Rationale and alternatives

**Why Tree Borrows, not Stacked Borrows.** Tree Borrows is Miri's newer model, and it accepts real
code that Stacked Borrows rejects. For example, a `&mut` that is never written survives foreign
reads, and a raw pointer from a reference to one element of an array may access the rest of the
array. Its state is a tree of tags with a permission each, which maps onto fixed-size bit masks.
Stacked Borrows' per-location stack doesn't map as well. An earlier prototype of Stacked Borrows
in Kani ([#3475](https://github.com/model-checking/kani/issues/3475)) didn't reach the point of
handling function calls and pointers in memory.

**Why track one byte.** Tracking every byte's tree would put the whole heap's aliasing state into
the symbolic program. One nondeterministically chosen byte, as `-Z uninit-checks` does, keeps the
state small and finds a violation at any byte, because some execution tracks that byte. The cost
is that the trace shows one byte, and that per-byte state can't be compared across bytes.

**Why follow a few tags.** A monitor that keeps every tag of the tracked byte needs a bound on the
number of live tags to keep its state small, and code that runs long, such as reference counting or
iterators in a loop, goes past any small bound, so its results become inconclusive. Tree Borrows
decides each tag on its own, so following one tag per role, chosen nondeterministically, checks
the same rules with no bound, and each execution's state stays a few bytes.

**Why retag where Miri retags.** Without the retags Miri performs at aggregates, transmutes and
returns, the checks verified programs that Miri rejects, such as a `Box` made by `Box::from_raw`
and read after a write through the raw pointer. Giving the pointers written at those sites the
unknown tag would be sound, but almost every harness would become inconclusive: `Box::new`
returns through a transmute, iterators return references, and closures are aggregates.

**Why inconclusive results fail.** Treating an unknown tag as "anything goes" would make the check
unsound. Treating it as an error makes every failure a candidate bug that users must triage. We
chose to fail with a distinct message. An alternative is a new verification result,
`UNDETERMINED`, next to `SUCCESS` and `FAILURE`, which needs changes in Kani's result reporting.
That's an open question below.

**Why calls replaced by a contract fail.** A `modifies` clause says which memory a function
writes, not through which pointer, and nothing about its reads and retags, which change the
borrow state too. Summarizing a replaced call by its `modifies` clause verifies programs that Miri
rejects: a callee that only reads through a raw pointer argument freezes the caller's active
reborrow, which the caller writes next. The callee's own `proof_for_contract` passes, since the
callee alone is well behaved, so the two proofs don't compose.

**Why a proof, and why it isn't enough.** The monitor encodes subtle rules: protectors,
conflicted reserved, interior mutability, wildcard accesses. The Verus proof makes the monitor's
code correct with respect to its specification, independently of the tests. It can't show that
the specification is Tree Borrows: the first version of the specification had four rules wrong,
and only the comparison with Miri found them. So correctness rests on both:
- the proof, for the code against the specification;
- differential testing against Miri, for the specification and the instrumentation.

**Not doing this.** Kani keeps reporting harnesses with aliasing undefined behavior as verified.
Its users write and audit `unsafe` code, and they have no way to find these bugs except Miri on
concrete inputs.

## Open questions

Each question has a proposal; reviewers' input is welcome on all of them.

- **Should inconclusive results be a third outcome (`UNDETERMINED`)?** It would also help other
  checks, for example the checks left unresolved when CBMC runs out of memory, which are shown as
  failed today. *Proposal:* keep failing with a distinct message for the first release, and
  propose `UNDETERMINED` separately, since it changes Kani's result reporting for every check.
- **Is the cost acceptable for an unstable feature?** The overhead against runs without the flag
  is still to be measured on the current branch, and 8 of the 427 challenge harnesses, all in
  Ch13, run out of memory or time with the checks. *Proposal:* yes. The check is opt-in per run,
  and verified results stay sound when the cost is high; the cost work continues after the first
  PRs.
- **Must `&self` calls through `&dyn Trait`, or calls replaced by a contract, work before a first
  release?** Both are inconclusive today, never unchecked. *Proposal:* no. The first needs the
  `UnsafeCell` layout of the concrete type behind a `dyn` value; the second needs contract
  clauses for a function's effects on the borrow state, a separate design.
- **Is the automatic loop invariant precise enough?** Apart from the three facts the compiler
  derives, it forgets the exact permission of every tag the loop touches, and users can't state
  more yet. *Proposal:* measure it on the loops of the verify-rust-std challenges before adding
  predicates for invariants.

## Implementation plan

The branch adds about 101,000 lines: 18,100 of code, 14,000 of tests and 69,200 of Verus proof. It
would land as a series of PRs, each reviewable and testable on its own:

1. **The monitor and its Verus proof** (the monitor's files in `library/kani_core/src`, the proof
   in `library/kani_core/verus`), with a CI job that runs the proof. Nothing calls the monitor
   yet. Open as a draft, [#5120](https://github.com/model-checking/kani/pull/5120), with an earlier
   monitor and proof of 5 November; to be replaced by the branch's.
2. **The instrumentation** (`-Z aliasing-checks`): the MIR pass, the library wrappers, the driver
   changes, the user documentation and the tests (456 in `tests/expected/aliasing`, each also run
   under Miri with Tree Borrows). It needs a CBMC release with #9238.
3. **Contracts:** loop contracts (the loop-head abstraction and its checks, spec mode) and the
   handling of function contracts. Loop contracts need a CBMC release with #9392, and a check
   that the open CBMC issue [#9393](https://github.com/diffblue/cbmc/issues/9393) (writes through
   loaded pointers missing from inferred write sets) does not affect the monitor's state.
4. **Follow-ups**, each with an issue: the gaps listed in "Current results", and `UNDETERMINED`.

## Out of scope / Future Improvements

- What fails closed today: the tags of pointers copied by memory intrinsics or atomic stores, or
  transmuted inside values that hold several pointers; every tag stored in memory, at the head of a
  loop with a contract and after a write of more than 64 bytes, or a copy, into a local whose first
  byte is in a union or an enum with several variants of more than 1 KiB; the `UnsafeCell` layout
  of unsized values; and pointers created from integers into an allocation with more exposed tags
  than exposure slots, or with more than 13 trees. After the head of a loop with a contract, so do
  an exposure the slots cannot follow, a protector end while a slot may hold a tag of a tree that
  a pointer created from an integer started, and a retag into the tracked allocation through such
  a pointer or tree, after which every access fails closed.
- Contract clauses for a function's effects on the borrow state, so that calls replaced by a
  contract can be checked: being explored, to be proposed separately.
- The proof of loops with contracts for pointers created from integers.
- Predicates for loop invariants and contracts such as `can_read(r)` or `can_write(r)`, for loops
  where the automatic invariant is too coarse. Permissions only move one way, so "at least this
  permission" facts survive induction.
- Stacked Borrows as a second model, and running the checks on crates.io crates with
  `autoharness`.
