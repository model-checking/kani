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
pointer, it reports a failure, never a success. Footprint contracts, an opt-in extension, describe
the accesses a function makes through its pointer arguments, so that the calls a contract replaces
can be checked too, and, in a further opt-in mode, verified where a proof covers them.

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
- loops with loop contracts checked for every iteration, not only up to an unwinding bound;
- with footprint contracts, calls that a function contract replaces checked against the function's
  accesses, which its own proof establishes for every caller, and, in the ungated mode, harnesses
  that rely on such calls verified where the proofs cover them.

The downsides:
- **Cost:** the checks are expensive, and some harnesses run out of memory or time with them.
- **Inconclusive results:** many programs can't be checked yet: about a seventh of the regression
  programs and more than a quarter of the verify-rust-std challenge harnesses we ran. Common
  causes are pointers whose origin the checks lose, references that the checks cannot retag (too
  deep in a value, for example), and calls that a function contract replaces without a footprint.
  These results fail with their own message, so users must read it to tell them from bugs.
- **Gated footprint stubs:** by default, a harness that relies on a footprint stub never verifies:
  it fails as GATED. The opt-in ungated mode lets it verify only where the stub soundness proof
  covers the call, which Kani checks: footprints of reads and writes through pointer arguments,
  their fields and statics, with conditions, `frees` items and keeps, and functions that run loops
  with contracts. It rests on two premises that Kani does not check (see "The ungated mode").
  Recursion, calls that the checks cannot follow (through a function pointer or `dyn`), and most
  combinations of these items with each other or with loops with contracts stay GATED.
- **Only Tree Borrows:** the rules are Tree Borrows'. Programs that only Stacked Borrows rejects
  pass. Rust has not adopted an official aliasing model, and a future official model may differ
  from both.

## User Experience

The check is enabled with `-Z aliasing-checks`, for `kani`, `cargo kani`, `kani verify-std` and
`autoharness`, and can be combined with `-Z uninit-checks` and `-Z valid-value-checks`. The checks
need no library API or attribute changes. Existing harnesses work as they are, including those
with loop contracts and `proof_for_contract`: users don't write anything about tags or permissions
in invariants, `requires`, `ensures` or `modifies`. Footprint contracts (`-Z aliasing-footprints`,
see "Footprint contracts") add an attribute that lists a function's accesses through its pointer
arguments, and predicates of the borrow state for loop invariants; `-Z aliasing-footprints-ungated`
lets a harness that relies on their stubs verify where the stub soundness proof covers it.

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
deallocating memory such an argument points to; an access through a pointer created from an
integer that no exposed pointer allows; and, whatever the pointer's tag, as in Miri, a write to or
a deallocation of read-only memory (the memory of a constant, a promoted value or a literal, or a
static without interior mutability that is not a thread-local), and an atomic load of it that needs
writable memory (an ordering other than `Relaxed`, or wider than a pointer).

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

Each choice of the tracked byte and of the tags the monitor follows (see "The monitor") is a *run*
of the checks. After a run's first report, of undefined behavior or "cannot check", that run
reports no more undefined behavior: the proof that reports are right covers only a run whose
earlier results all passed. Other runs, which track another byte or follow other tags, still
report later violations on the same path. Without footprint contracts, the run's later "cannot
check" results are dropped too. A report computed under an over-approximation (after the head of a
loop with a contract, at or after a footprint stub, or in the proof of a footprint) goes on with a
sentence that starts with "This report may be a false alarm" and names it:

```
Failed Checks: Undefined Behavior: memory accessed through a reference or pointer whose borrow was invalidated by a conflicting access (aliasing checks). This report may be a false alarm: Kani computed it after the head of a loop with a contract, from a summary of the states that the loop's iterations may reach, which can include states the program never reaches
```

Such a report still fails the harness. To tell whether it is real, check the code without the
over-approximation, with the loop unwound for example, or run it under Miri.

## Software Design

**Instrumentation** (`kani-compiler`, a new MIR transformation pass,
`kani_middle/transform/check_aliasing.rs`). Every reference the program creates gets a *tag*,
held as a byte (see "The monitor") in a ghost local next to the pointer, or next to each pointer in
a local aggregate. A union holds tracked pointers only if all its fields but one have no bytes, as
in `MaybeUninit<T>`, since every write to it then writes that field; a pointer read from any other
union has the unknown tag. Raw pointers keep their parent's tag. The pass inserts calls to a
library model for:
- every memory access (reads, writes, and the memory intrinsics);
- every retag (below);
- function entry and return (reference arguments, and the places passed in place, are protected
  while the function runs);
- deallocation, which is also a write access;
- exposing a pointer's address, and creating a pointer from an integer.

Direct reads and writes of a local whose address the program never takes are not checked, since
no pointer reaches it, except after a drop whose glue may keep a pointer to it (a `Drop` impl
outside the standard library, or a drop through a trait object): from there on, they are checked
too. The checks' state is set up once per execution, where the harness starts: a harness that the
running harness calls as a function fails as unsupported at its start, which would start the
checks over.

Tags travel across calls through a small buffer, up to 8 pointers in the arguments and 8 in the
returned value, keyed by the callee: the function for a direct call, the trait method for a call
through `dyn` (a drop of a trait object calls the drop glue through `dyn` too), and, for a call
through a function pointer, the function's address and a key of the pointer type's signature. If
that signature differs from the function's in more than lifetimes, `unsafe` and the kind of each
pointer (a reference, raw pointer or `Box` may stand for another whose pointee has the same kind of
metadata), as a transmuted function pointer's can, the callee's pointers get the unknown tag; so do
those of a shim called through a function pointer, such as a `#[track_caller]` function's. A
closure coerced to a function pointer is named by the address that the coercion gives it and by the
coerced signature's key. It takes its arguments as one tuple, so it accepts their tags only where
its list of pointers matches the caller's, which the depth limit of the tracked paths can break for
deeply nested arguments. A call of an intrinsic whose fallback body Kani compiles, such as
the one behind `mem::swap`, passes the tags as a call of any other function does. The result of
`black_box` is retagged like a copy with a retag, which is how Miri evaluates it.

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
  the function's protectors end;
- where Miri retags an argument at the caller's type as well as at the callee's, because the two
  types may differ (a closure called through `FnMut::call_mut`, any call through a function
  pointer), the caller first retags the argument at its own type, protected for the call. The
  result of a call through a function pointer is retagged at the caller's type too, and a
  variadic call retags only its fixed parameters.

Only a `Box` with the global allocator is retagged (`Ty::is_box_global`, the test Miri uses); the
pointer of any other `Box` keeps its tag, like a raw pointer. A retag the checks cannot perform
fails as unsupported where Miri performs it: a reference or `Box` more than 8 levels deep in a
value, after its first 16 pointers, inside a slice or trait object passed by value, or past the
first 8 pointers in a call's arguments or in its returned value; and a transmute whose source holds
references or `Box`es that the checks cannot match with the destination's pointers.

The retag of a shared reference must know which bytes of its referent are inside an `UnsafeCell`.
The checks take them from the referent's type, walked as Miri walks it: runs of byte ranges,
repeated over the elements of an array or of a slice tail, up to the length in the reference's
metadata. For a trait object, each vtable that Kani builds ends with a function that answers for
the vtable's type. Where the checks cannot tell (a vtable in a constant's memory, a value that ends
in a trait object after other fields or inside an `UnsafeCell`, an `UnsafeCell` whose trailing
padding depends on the length of the slice at its tail, or cells in more than 64 ranges), creating
the reference over the tracked byte fails as unsupported.

Two rules make calls cheaper, without footprint contracts. A reference made only to be passed to
a call, of exactly the type of the callee's parameter, takes the tag of the pointer it is made
through, since the callee's entry retag creates the protected child from it. And a function that
only reads (nothing it runs writes, frees or exposes memory or runs code the checks cannot see,
and its result holds no pointer) keeps only the read of its entry retags, with no protector. Both
allow and forbid the same accesses as the retags they replace.

**Tags of pointers in memory** (*shadow tags*). When a pointer is stored in memory, its tag is
stored in CBMC's shadow memory, and it is read back when the pointer is loaded. A copy by a memory
intrinsic (`copy`, `copy_nonoverlapping`) and `realloc` keep the tags of the pointers in the bytes
they copy: by the pointers' paths for one value of a type whose pointers the checks list, and
otherwise in the first 8 words, where the source and the destination both start at a word. Other
writes forget the tags in the words they overwrite, and a larger copy forgets those of the whole
object it writes. A call of a C function, whose writes the instrumentation can't see, advances a
generation counter that invalidates every stored tag, and the head of a loop with a contract, whose
havoc it can't see either, forgets the tags of what the loop may write (see "Loop contracts"). A
pointer loaded where no valid tag is stored gets the unknown tag.

The pointers in the initial value of a static, a constant or a promoted value have the root tag of
the allocation they point to, as Miri places them, and a C call or a loop's havoc forgets them as
it forgets stored tags. The root tag lets the program write, but that allocation may be read-only:
the memory of a constant, a promoted value or a literal, or a static without interior mutability
(not a thread-local, which each thread copies into writable memory). Miri rejects a write to it and
a deallocation of it whatever the tag, and an atomic load of it that needs writable memory, and so
do the checks: the compiler records the globals whose allocation is immutable, and the checks fail
such a write, deallocation or load as undefined behavior.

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
Kani compiles. Verus 0.2026.10.04 verifies 3417 obligations with no errors, and 3436 with
`--cfg watched_annot`, which adds the completeness theorems for the mask code's own runs; both
counts include the stub soundness proof of footprint contracts (below), and nothing is assumed or
admitted. The specification is Tree Borrows' semantics at one location, transcribed from Miri: the
trees of tags of the allocation and of the references created from pointers with exposed
provenance. For the monitor Kani runs, with any number of exposure slots, and with pointers
created from integers, the theorems state:
- no false alarm: whatever tags the slots hold, at an event the specification accepts, the
  monitor reports no undefined behavior (it may fail closed);
- no missed failure: if the specification rejects an event, some choice of slots gives a run of
  the monitor that reports undefined behavior or fails closed at that event or before it.

The no-false-alarm theorem covers a report only on a run whose earlier results all passed and whose
events are the program's own. So a run reports nothing after its first report, and a report
computed after the head of a loop with a contract, in or after a footprint stub, or in a
footprint's proof, where the monitor's state is not the program's, says that it may be a false
alarm (see "User Experience").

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
  only a local write makes a tag active;
- a protected slot that no access of the loop at the tracked byte can be local to keeps the
  initialization it had where the loop starts: only a local access initializes a tag.

A root counts only where its pointer may reach the tracked byte: a reference's at the bytes of its
pointee, a raw pointer's there too if every use of it in the loop is an exact access inside its
pointee, and otherwise at every byte of its allocation, so a pointer into another allocation adds
nothing. If every use is exact and at fields of the pointee or at elements of an array with
constant indices, such as `x[0]`, the root counts only at those parts. A tag that the loop loads
from a local's own memory, which the loop does not write, is a root as well. In the proof of a
contract, the function's body runs in a closure that may reach an argument through a shared
reference to the local that holds it, and a tag loaded through such a reference is a root in the
same way.

The functions a loop calls access memory through the pointers the loop passes them and through the
globals they name, which are roots of their own. A pointer a call returns derives from these,
unless the callee may reach memory the scan cannot name or loads a pointer from memory, directly or
by copying it into one of its own locals (with `ptr::copy`, for example): such a callee makes the
allocation's root tag, the parent of every tag, a root too, and so does a constant
pointer that the loop passes to a call, such as a string literal. The scan follows each pointer a
function writes through back to where it comes from: an argument, one of the function's own
locals, or anything else (a load from memory, a global, a call's result). A call or a drop is a
write use of the pointers the loop passes it only if its callee may write through them, and a
callee's writes to its own locals count for nothing, since no access reaches them after it
returns. A raw borrow of a local that the loop passes to a call is a use of that local, as a
reference to it is. The globals' roots are written through only if some function the loop runs may
write memory, and the root tag only if some callee may write through a pointer it did not get from
the loop; either is also written through if the loop writes through a pointer a call returned. A
written root tag keeps no slot valid at the head. When a callee may write through a pointer it did
not get from the loop, the pointers the loop stores in memory count as written through too, since
that code may load them and write through them.

This refinement is what lets a loop write through a reborrow of `&mut x` and the code use `x`
after the loop. The compiler's account is checked, not trusted: where each iteration ends, the
instrumentation checks that the iteration kept these facts, and fails as unsupported if it
did not, so a wrong account costs precision, never soundness. A loop whose iterations can return
to the head without that check fails as unsupported too.

Tags created by earlier iterations are not kept: a slot that an earlier iteration filled is free
again at the head, the tag locals of pointers the loop assigns are set to the unknown tag there
(and added to the loop's write set), and the tags stored in the objects the loop may write are
forgotten: the objects of its written roots and of its `loop_modifies` targets, the globals its
callees may write, and the locals in memory it changes. Where the compiler cannot name these
objects (a write through an unknown tag or through a pointer a callee did not get from the loop,
calls that may allocate, or a harness that replaces function bodies), the head forgets every stored
tag. So a reference an earlier iteration created is inconclusive if used, never unchecked, as is
one stored before the loop in memory the loop may write.

The invariant is a specification, which the program does not run. It is evaluated in *spec mode*,
where monitor operations are no-ops, so reading through a reference in an invariant doesn't change
the borrow state. As a quantifier's predicate does, it calls copies of the functions it reaches
that neither the checks nor CBMC's checks of the loop's write set instrument. An invariant that
calls a predicate of `kani::alias` (see "Footprint contracts"), whose value depends on the borrow
state, calls the program's own functions instead. Without `-Z loop-contracts`, CBMC does not check
a loop's contract and unwinds the loop: the checks then give it no head and follow its iterations
as any other code, and its invariant stays a specification that they do not instrument.

Since the program never evaluates a loop contract's clauses, a function with a loop whose contract
has a clause that may write memory, assume, allocate, or call a function outside Rust or without a
body (the invariant, or the code of a `loop_modifies`, `loop_decreases`, `on_entry` or `prev`
clause) fails as unsupported where it starts, whether or not the loop runs. So does every function
with a loop contract where a panic ends an execution without a failure, so that a clause's panic
would cut the executions that reach the loop: in a harness that expects a panic, where the panic
would count as the expected one; in the check of a contract that permits a panic (`panics_if`,
`panics_only_if`); and with `--prove-safety-only`, which turns a panic into an assumption. Kani
compiles the harnesses that expect or permit a panic into codegen units of their own, so the rule
does not reach a harness that does neither. This walk of clause code, the walks of a footprint's
clauses (see "Footprint contracts") and the scan of the functions a loop calls read the fallback
body of each intrinsic that Kani does not model as a function's, since Kani runs it, and fail
closed at a call they cannot resolve. Kani also checks each evaluation of these clauses for effects
as it runs (see "Function contracts").

Both iterations start from the slot choices made before the loop, and the head resets the exposure
slots that the first iteration filled or exposed. So after the head of a loop with a contract, an
exposure that the exposure slots cannot follow makes every later access through a pointer created
from an integer fail as unsupported.

The Verus proof shows that when the check at the end of an iteration passes, the state there is
one the head allows, and that Kani's check, as CBMC runs it, with each loop's first iteration
before the arbitrary one, catches every violation of the program's unrolled run, for several and
nested loops, any number of exposure slots, and pointers created from integers. It holds for any
roots: the checks where each iteration ends decide what the head assumes from them, so the
compiler's roots are not trusted. It also shows that CBMC's havoc can give the arbitrary iteration
the values of the unrolled run at every head, or else one of CBMC's checks of the loop's contract
fails, which is a report too. The theorems take as given, unproved, a model of CBMC's encoding of
loop contracts and of the program (the havoc changes only the write set, evaluating the invariant
changes no value of the program, and loops do not allocate), that the havoc leaves Kani's own
state and the roots' pointers as the first iteration left them, that the roots the code computes
are the model's, and that the head forgets the stored tags of every object the havoc may change.

**Function contracts.** `proof_for_contract` checks the function with the aliasing checks, as any
harness, and its `requires` and `ensures` clauses run in spec mode. A call that a contract
replaces (`stub_verified`, and the inner calls of a recursive function under
`proof_for_contract`) fails as unsupported, inside a contract clause too, unless the function has a
footprint: a contract describes the values a function reads and writes, not its Tree Borrows events
(see "Rationale"). As on upstream main ([#5372](https://github.com/model-checking/kani/pull/5372),
[#5400](https://github.com/model-checking/kani/pull/5400)), each evaluation of a clause fails
verification if it leaves memory that existed when it started changed, deallocates such memory,
calls foreign code, assumes a condition or panics: a `requires`, `ensures`, `modifies`, `panics_if`
or `panics_only_if` clause, an argument of `old`, a loop contract's clause, and here also a
footprint's clauses. So a clause cannot cut the executions that the aliasing checks follow: not
through a call of a `#[kani::stub]` replacement that has an effect, an effect in a `requires` clause
([#3213](https://github.com/model-checking/kani/issues/3213)), or a panic where a panic is no
failure.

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
- Kani checks that every read and write through a raw pointer is aligned for the pointee type, in
  every crate, the standard library included, and in every mode, as in the open upstream PR
  [#5413](https://github.com/model-checking/kani/pull/5413). rustc's own check, which stays on,
  runs only with UB checks on and misses some accesses (discriminant reads, call arguments, slice
  elements behind raw pointers). The new pass runs before the other instrumentation, so its checks
  come first. Its limits: the pointer that an atomic intrinsic takes, the alignment that
  `ptr::swap_nonoverlapping` requires, the accesses that MIR optimizations delete when UB checks are
  off, and a false alarm where a contract replacement writes a `modifies` target behind a
  misaligned pointer.
- `kani-driver` passes the flag through, compiles the user's crates at `-Zmir-opt-level=0` (MIR
  optimizations remove reborrows and copies that retag, on the strength of the rules the checks
  verify), has the compiler of every crate reject the settings that change which MIR passes run
  (`-Z mir-enable-passes` entries that Kani does not add, `-Z inline-mir=yes`,
  `-Z mir-opt-bisect-limit`), and keeps CBMC's shadow-memory field declarations out of the bodies
  it generates for missing functions.
- `kani_metadata` gets the new unstable feature and, for each harness, the statics that hold the
  checks' state. Harnesses with contracts or loop contracts keep them out of CBMC's havoc of
  statics, and every `modifies` check lets the instrumentation write them.
- The uninit and valid-value instrumentation skip the aliasing monitor, and the aliasing
  instrumentation skips the memory initialization model, so that the checks can be combined.
- With the checks, code generation ends each vtable that Kani builds with the function that tells
  which bytes of the vtable's type are inside an `UnsafeCell`, generates a function that tells
  whether an object is a global with an immutable allocation, and asserts each check of undefined
  behavior once without a label and once per label that the codegen unit can produce. Where the
  label is a constant, as on every path that passes no over-approximation, CBMC's symbolic
  execution drops the assertions of the other labels.
- Quantifiers (`kani::forall!`, `kani::exists!`) work with the checks. Kani encodes a quantifier
  by its predicate's value, which the program never runs, so the predicate is evaluated from
  copies of it and of the functions it calls without the aliasing instrumentation; the program's
  own calls of those functions stay checked. A predicate that contains a loop stays unsupported,
  as it is without the checks.
- The proc macros change in three places: the loop-invariant closure is marked, so the pass
  doesn't instrument it; the guard around a contract clause ends with the clause; and control flow
  that leaves a clause (`?`, `return`, and `break` or `continue` out of it) is a compile error,
  also where a macro expands to it, as in the open upstream fix
  [#5324](https://github.com/model-checking/kani/pull/5324).
- A contract proof that fails as vacuous (no execution reaches the contract's check, or no input
  satisfies its precondition, as upstream main reports since
  [#5337](https://github.com/model-checking/kani/pull/5337)) gives the reason in SARIF and in the
  JSON export's `failure_reasons`, which main's JSON export does not give yet
  ([#5348](https://github.com/model-checking/kani/issues/5348)).
- With the checks, a `kanitool` attribute that no expansion of Kani's macros wrote is a compile
  error, and a call of the contract-clause guard that the contract macros did not write fails as
  unsupported, so a harness cannot turn the checks off with Kani's own markers. Code that copies
  the spans of Kani's macros can still forge them, as for Kani's other checks
  ([#5318](https://github.com/model-checking/kani/issues/5318)).

### Footprint contracts

A footprint (`-Z aliasing-footprints`, with `-Z function-contracts` and `-Z stubbing`) lists the
accesses a function makes through its pointer arguments, in order, so that a call that the
function's contract replaces can be checked:

```rust
#[kani::footprint(wr(r), rd(p))]
#[kani::modifies(r)]
unsafe fn write_then_read(r: &mut u8, p: *const u8) -> u8 {
    *r = 1;
    unsafe { *p }
}
```

The items are:
- `rd(src)` and `wr(src)`, a read or a write through a source: an argument, a pointer field of one
  (`arg.field`), or a static (`static G`, accessed through its allocation's root). The access
  covers the whole pointee, elements `src[lo..hi]` of it, or bytes `src.bytes[lo..hi]`;
- `if cond { .. } else { .. }`. Conditions and ranges are evaluated once, when the function
  starts;
- `frees(b)`, the deallocation of the pointee of a `Box` argument;
- keeps, for the pointers the function returns or stores: `returns(..)`, and
  `stores((*out).field = ..)` at a `modifies` target. A kept pointer is a new mutable or shared
  borrow from a source (`keep_mut(src)`, `keep_shr(src) as Frozen`), the source's own pointer
  (`same(src)`), or another kept pointer's tag (`same(ret...)`). The stub cannot create
  references, so a kept result is a raw pointer.

**The proof.** `proof_for_contract` checks the body against the footprint for every borrow state of
the caller at once. At the call, every tag stored in memory is forgotten and the monitor's state
becomes that of the most general caller: each pointer argument gets any tag consistent with it, and
the entry retags run as assumptions, and with a static source, every static that the program may
write gets any bytes; a static that the proof cannot write fails it as unsupported. In read-only
memory, where every write and every deallocation is undefined behavior whatever the pointer and
every read is allowed, the references a caller holds make no difference, so there the most general
caller holds none that the checks follow: the body may read a constant, a literal or an immutable
static that no footprint item names. The proof assumes that the footprint's accesses are allowed
from that state. The body then runs with every check, and where it returns, every reference that
existed at the call must have at least the permissions that the footprint's accesses leave it, and
every kept pointer the tag its keep declares. The harness's own code after the call is checked where
the call left the tracked byte alone, and fails as unsupported elsewhere. The proof fails unless
some execution of its harness runs this check, also in a harness that expects a panic.

The proof evaluates the footprint's clauses, which the program never does: its conditions and
ranges (those of `where` clauses too), the boxes of `frees` items and the `Deref` through which a
source reaches its field, before the body, and the `Deref` through which a kept pointer's field is
reached, after it. So it fails as unsupported where that code may write memory, assume, allocate,
or call a function outside Rust or without a body, which could leave the body only some of the
states it must check, and, in a harness that expects a panic or with `--prove-safety-only`, where
it may panic. Otherwise a panic there is a failure, also in the check of a contract that permits a
panic: Kani never permits a panic while a clause is evaluated.

**The stub.** `stub_verified` replaces the body by a replay of the footprint's accesses against the
caller's state, between the function's own entry retags and protector ends, and gives the kept
pointers their tags. So a caller's undefined behavior at the call, or later through its arguments or
the kept pointers, is reported. A footprint may describe more accesses than its function makes, so
these reports say that they may be false alarms: a report of the replay names the item and the
function, and a later one the function of the last stub that began. For the same reason, the replay
applies no rule of read-only memory: a footprint may declare a write that the function never makes.
A harness in which an execution reaches a stub's call and none returns from it fails too: the checks
after the call would hold vacuously. For this failure, and for a proof that runs no check, no check
fails: SARIF and the JSON export (`failure_reasons`) give the reason. Each range of the footprint
must lie inside the allocation that its source points into, as the function's own access must, or
the stub fails a check that says so. A call where the footprint writes memory that two unprotected
pointer arguments reach fails as unsupported, unless the proof is a generated pointer harness
(`#[kani::pointer_harness(N)]`) whose window covers the call: such a harness gives each raw pointer
and reference argument of the proof's call either the harness's own pointer or any place in a window
of `N` bytes, at the start or at the end of one buffer with arbitrary contents.

**The gate.** Each stub adds a check of its own class. By default it fails, since footprint stubs
are not proved sound for every footprint. A harness whose only failed checks are these is reported
as GATED, which is still a failed verification:

```
** GATED: the only failed checks are footprint gate checks: the harness relies on footprint stubs of the aliasing checks, which are not proved sound yet.
```

By default, the gate's check comes first in a stub, before its clauses in any order of the
contract's attributes, so that a clause that panics or assumes cannot hide it, and the compiler
rejects a stub where code runs before its start. So by default a harness that relies on a footprint
stub is never VERIFIED: it is GATED, or it fails with the undefined behavior that the stub's replay
finds.

**The ungated mode.** With `-Z aliasing-footprints-ungated` as well, the gate's check, after the
replay of the footprint's accesses, passes where the stub soundness proof (below) covers the call,
so that a harness that relies on footprint stubs can be VERIFIED. Kani gives the mode to the
compiler only through this option: it rejects a crate that the compiler built in the mode through
its own arguments (from `RUSTFLAGS`, say). For `write_then_read` above, with this proof and caller,
both harnesses verify in the ungated mode, and without it the caller is GATED:

```rust
#[kani::proof_for_contract(write_then_read)]
#[kani::pointer_harness(2)]
fn check_write_then_read() {
    let mut a: u8 = kani::any();
    let b: u8 = kani::any();
    unsafe { write_then_read(&mut a, &b) };
}

#[kani::proof]
#[kani::stub_verified(write_then_read)]
fn caller() {
    let mut x = 0u8;
    let y = 7u8;
    let _ = unsafe { write_then_read(&mut x, &y) };
}
```

The gate passes only where all of these hold:
- **The footprint:** reads and writes through arguments, their fields and statics, with
  conditions, `frees` of its `Box` arguments, and keeps (`returns`, `stores`). Of the footprints
  that combine static sources, `frees` items and keeps, only two kinds pass: a static source with
  `frees` items, and a static source with keeps none of which is `same(ret...)`. A proof with an
  execution that keeps two or more new borrows (`keep_mut`, `keep_shr`) below one reference that
  the function created keeps the gate closed. A function that runs a loop with a contract, whose
  invariant may use the `kani::alias` predicates, can pass only if its footprint has no static
  source, `frees` item or keep, also where the loop runs in a function that it calls. A function
  that may call itself keeps the gate closed, whatever its footprint, and so does one that, or a
  function it calls, makes a call that the checks cannot follow (see "Recursion"). The gate's
  message names the reason.
- **The proofs:** every proof that the harness relies on verified in the same run (kani-driver
  runs them first), and none is a `should_panic` harness. For the instantiation that each stub
  replaces, one of them is a generated pointer harness that returned from a call with each pointer
  argument alone at the start of an allocation that ends where its pointee or the footprint's last
  range in it ends, and every execution of it with the harness's own pointers had them so. Where
  the call's pointers share an allocation, they must fit in the window of a generated proof that
  returned at every placement of its pointers in the window. A memory predicate of the proof that
  asks about memory outside an allocation voids the proof, and one that asks about memory past the
  window voids it for pointers that share an allocation.
- **The run and its builds:** the run must keep every check. An option that turns checks off,
  assumes panics away (`--prove-safety-only`) or drops executions, an unstable feature or a CBMC
  argument that Kani does not know to keep every check, and `#[kani::stub]` in the harness keep it
  GATED, with a line that names the option. So does `--no-unwinding-checks`, under which Kani's
  results, those of contracts and loop contracts included, hold only up to the unwinding bound, and
  a crate whose compiler ran with Kani options other than those kani-driver passed it (from
  `RUSTFLAGS` or cargo's configuration) or read an environment variable that can change the code it
  builds (the variables that only change its logs excepted): the compiler records both, and a build
  that cargo reuses keeps the settings of the run that made it until `--force-build`. Kani rejects
  some rustc settings in the build of every crate, dependencies included, with an error that names
  the setting: in this mode, unless `--prove-safety-only` (which keeps every stub GATED anyway),
  rustc's UB checks turned off (`-C debug-assertions=off`, `-Z ub-checks=no`, an optimization level
  above 0, or a cargo profile's `debug-assertions = false`), and every function that the harnesses
  reach and that contains custom MIR, on which rustc runs none of its checks, written or inlined
  into it by `#[rustc_force_inline]`; in any run with the aliasing checks,
  `-Z mir-opt-bisect-limit`, `-Z mir-enable-passes` entries that Kani does not add, and
  `-Z inline-mir=yes`. Kani does not check other rustc options, such as `--cfg`. Nor does it check
  enum validity inside the standard library's own code, in this mode as in any other: rustc inserts
  that check only in crates whose dependencies have a `#[panic_handler]`, which core and alloc do
  not, and Kani's library builds std with debug assertions off. Kani checks the alignment of reads
  and writes through raw pointers itself, in every crate (see "Small changes elsewhere").
- **Placement:** the placement check counts every pointer that the call's arguments carry, in any
  field (a null pointer, which points into no allocation, does not count), and a type that can hide
  one, such as a union, keeps the gate closed. The pointers into the tracked allocation have tags
  that the checks know, are aligned for their pointees, and are placed as the proof covered them:
  one pointer in each allocation, or, in at most one allocation, raw pointers that fit in the
  generated harness's window. Every range of the footprint there goes through one of them.
- **What the body can observe:** no pointer into an allocation that exists at the call was stored
  in memory since the harness started, where the body could load it, and no pointer of the call
  points into a global (a static, a thread-local, a constant or a literal), which the body could
  name. Stores of integers of a pointer's size or more, read-modify-writes of atomics, copies of a
  global's initial data that holds a pointer, stores of values that hold a union or whose pointers
  the checks cannot list, and the `modifies` targets that earlier stubs havoc, once they can hold a
  pointer, count as stores.
- **Values:** the stub's inputs (the pointees of its references and `Box`es, of its raw pointers
  outside the window, and of the pointers stored in them), the elements that its ranges reach and
  its arguments passed by value hold values of their types, and its slice references' lengths fit in
  `isize::MAX` bytes. None of these values holds a function pointer: no harness can generate one, so
  no proof covers the function pointers that a caller passes. The proof checks the function's
  results the same way. The stub's value havocs must produce every value that the run's checks tell
  apart: Kani's own `kani::Arbitrary` of scalars, arrays, tuples, `Option` and `Result` for a
  result, and a type whose every byte pattern is a value for a `modifies` target, and for a result
  too with `-Z valid-value-checks`. With `-Z uninit-checks`, no stub passes.
- **The theorem's fragment:** no pointer created from an integer, no exposure into the tracked
  allocation before the first stub, no head of a loop with a contract before the call, no call
  inside the proof of another footprint, no way in which a panic ends an execution without a
  failure (a harness of the codegen unit that expects a panic or checks a contract that permits
  one, or `--prove-safety-only`; there the gate fails where the stub starts, as by default, since a
  panic in the stub's clauses would stand for one of the program's), and contract clauses without
  effects (no assumption other than the stub's postcondition, no write outside their own frames, no
  call through a pointer or of a function outside Rust or without a body, and no loop with a
  contract). An `extern` static counts as pointing into every allocation.

Every other stub keeps its gate. In the ungated mode, a pointer created from an integer after a
stub fails as unsupported. There the gate's check says that the conditions under which footprint
stubs are proved sound do not hold at the call, and a harness whose only failed checks are gate
checks is reported as:

```
** GATED: the only failed checks are footprint gate checks: the conditions under which the footprint stubs are proved sound did not hold at some of the harness's calls (the gate checks' messages say at which calls, and why).
```

The mode also rests on two premises that Kani does not check:
- In the default mode, the stubs assume that the program's runs have no validity error that the
  gate cannot see: every reference and `Box` inside the values that the gate checks is aligned and
  points to memory it may access, which the valid-value predicate does not check. The default
  checks do not check it either.
- The gate's check of values covers only the types whose values the valid-value predicate describes
  exactly: `bool`, `char`, integers, floats, thin pointers (not references or `Box`es to uninhabited
  types, which have no values), `NonZero`, `NonNull`, and arrays, tuples, closures, structs and
  enums of these whose tags the predicate checks exactly (an enum with a gap between its
  discriminants, for example, is not one). Scripts pin that list against Kani's source, case by
  case; it is not proved. A harness whose stubs involve another type stays GATED.

**Recursion.** Kani detects recursion itself, also through other functions and closures. The proof
of a recursive function's footprint checks one call of the body, with the footprint's stub at the
inner calls, so it is reported as GATED in both modes, and so is a harness that relies on the
function's stub: the stub soundness proof does not cover the induction. The proof of a recursive
function that keeps or frees pointers fails as unsupported, and so does an inner call of another
instance of a generic function. In the ungated mode, a footprint whose function, or a function it
calls, makes a call that the checks cannot follow keeps its stub GATED, since such a call may reach
the function again: a call through a function pointer (also inside the `Fn*` shims of a function
pointer type), a call of a `dyn` method or the drop of a trait object, an explicit tail call, a call
whose callee does not resolve, and any call of a function whose calls reach more than 4096
functions, where the checks stop following them. Before aliasing-core `4996631a5`, a call through a
function pointer that the caller passed did not keep the gate closed: no proof harness can generate
a function pointer, so the proof never made that call, and in the ungated mode a harness could be
reported as VERIFIED although the call had undefined behavior. The default mode, which keeps every
footprint stub GATED, was not affected.

**Loops.** With footprints, a loop with a contract gives each pointer it carries from one iteration
to the next any tag that the loop's head allows, instead of the unknown tag. Where the loop starts
and where each iteration ends, each carried pointer must have a tag the head can choose, every
borrow above it must allow the accesses the program may make through it, it must be derived from
every borrow that the head assumes only the loop's own accesses reach, and the relations between the
loop's pointers must still hold; otherwise the check fails as unsupported. The head relates a
carried pointer only to the watched and the protected tag, so this check can fail, also for a
program without undefined behavior, where the loop accesses memory through a carried pointer that an
older reference still covers, such as the reference the pointer was derived from before the loop, in
a run that follows that older reference in an exposure slot. With a `loop_modifies` clause, the head
forgets only the tags stored in the clause's targets and in the locals in memory that the loop
assigns, unless the loop's callees may allocate. In the ungated mode, a loop that carries pointers
fails as unsupported after a footprint stub.

The end check of a proof compares initialization only for the references that a protector covers,
the only ones for which it matters, so the head of a loop in the body, which may initialize any
other reference, does not fail it. With a footprint that holds, the proof of a function whose body
runs a loop with a contract verifies when the loop accesses memory through reference arguments, or
through pointers that it derives from them in each iteration. A raw pointer argument that the loop
reads, or a pointer made before the loop and read at offsets in it, is a root at every byte of its
allocation, and the proof then reports a failure that the body does not have; an argument that the
body assigns in the loop makes the proof fail closed.

**Predicates for loop invariants.** With footprints and `-Z loop-contracts`, `kani::alias`
describes the borrow state in a loop invariant: `usable_rd(&r)` and `usable_wr(&r)` (every tag
the monitor follows that `r` is derived from allows a read, a write), `on_path(&r)` (every
followed tag that is not disabled is one `r` is derived from), `above(&p, &q)` (every followed
tag that `p` is derived from is one `q` is derived from), and `known(&r)` (the checks know `r`'s
tag), for variables that hold a reference, a `Box` or a raw pointer:

```rust
#[kani::loop_invariant(i <= n && kani::alias::usable_wr(&r))]
```

The checks check each predicate the invariant evaluates as a clause of its own where the loop
starts and where each iteration ends, and assume it at the head (`known` excepted). The
predicates themselves evaluate to true, so an invariant that negates one, or joins one with `||`,
can fail although it holds. Elsewhere, a predicate fails as unsupported, and a quantifier whose
predicate reaches one is a compile error.

**The stub soundness proof.** The Verus crate also proves the theorem that the ungated mode relies
on: if a program with a function's body fails the aliasing checks, Kani reports a failure of the
program with the function's footprint stub, at a call whose placement the footprint's proof covered.
It covers any number of stubs in a harness, the monitor code that Kani runs, the proof's own
harness, the entry retags of the proof's arguments, and the proof's start from a caller that holds
no reference at a read-only tracked byte. Three models prove what the gate relies on at such a call:
- what the body can observe: in a model of values with provenance, independent of Tree Borrows, a
  pointer into an allocation that exists at the call derives from an argument that points into it,
  from a pointer into it that memory held at the call, or from its name if it is a global. So where
  no pointer into it was stored in memory, the body's pointers into it derive from the call's own
  (or, for a global that no argument points into, from the program's own names and initial data,
  as in every run of the proof), also at every call of a harness with several stubs, whose havocs
  of their `modifies` targets stand for their bodies' stores;
- allocation extents: a proof whose executions with its harness's own pointers are all separate and
  tight, one of them with the caller's values, covers the caller, and with several pointers some
  placement of the generated harness reproduces which of the call's pointers share an allocation;
- a body that reaches the tracked byte through a static's name fails its proof, where the byte is
  not memory that the body allocated, unless a `static` item of its footprint covers that access.

The theorems about the proof's own harness, the call of the function and the harness's code after it
back the verdicts of footprint proofs, also of functions whose bodies run loops with contracts,
within the limits listed below. Scripts that the tests run check, on Kani's source, where the
verified functions are called and where the gate's hypotheses are checked: the escape bit at every
store of a pointer, the check of globals, the count of a call's pointers, the gate's condition, the
walk of the stubs' clauses, kani-driver's record of the proofs, which types the valid-value
predicate describes exactly, that a stub's run never stops without a report, and the shortcut by
which the monitor skips the footprint hooks while no footprint is in use, so that they cost nothing
in harnesses without footprints. Another script applies edits that weaken each checked site and
requires a check to catch every one. The scripts check text, so a channel that no rule lists passes
them, and the link between the models and Kani's code is checked, not proved. With both cfgs
(`--cfg watched_annot --cfg fp_annot`) and the crate's patch that annotates the footprint model's
functions, Verus verifies 3739 obligations. Besides accesses through arguments and their fields, the
theorems cover, each with hypotheses on the code that the scripts pin:
- static sources, as raw arguments that hold the static's root; that the proof covers every value
  a caller can leave in a writable static that the body reads rests on the proof's havoc of those
  statics at its call;
- `frees` of a `Box`, at a caller's call, with the code around the replay checked by review only;
- keeps, for kept new borrows, at most one of them below a reference that the body created, and for
  `same` keeps, with the code around the verified keep functions checked by review only;
- the two combinations that the gate lets through, a static source with `frees` items, and with
  keeps none of which is `same(ret...)`; the other combinations of these items are proved as well,
  and stay GATED;
- loops with contracts in the function's body, whose invariants may use the `kani::alias`
  predicates: the end check and the keeps' checks after the loop, from the head's choices;
- recursion, under conditions on the frames that Kani does not check (with keeps and static sources
  too, not with `frees` in inner calls), so a function that may call itself keeps the gate.

**What fails closed.** In a proof: calls through function pointers or `dyn`, drops of trait objects,
exposures, deallocating memory that existed at the call and that no `frees` item names, keeping a
pointer into memory the function allocated, and the proof's check at a call other than the harness's
own call of the function. An automatic harness of a function with a footprint fails closed at its
start. In a proof or after a stub: accesses through pointers created from integers. At a stub: an
instantiation of a generic function that no harness proves. A `frees` item of anything but a `Box`
with the global allocator fails as unsupported too.

### Current results

The regression numbers are from the current branch, on Rust 1.102 (beta-2026-12-22), with CBMC
6.11.0 plus #9238 and #9392.

**Regression suite** (365 programs). Each is a Rust program with a `main`, graded by Miri's
verdict with Tree Borrows (`-Zmiri-tree-borrows`, nightly-2026-11-21): 229 have undefined
behavior and 136 don't. Kani verifies the same `main` with `-Z aliasing-checks`, an unwinding
bound of 10 and a timeout of 1,200 s.

| Source | Programs | Agree with Miri | Cannot check | Other failure |
|---|---|---|---|---|
| Miri's test suite | 257 | 225 | 28 | 4 |
| MiniRust's Tree Borrows tests | 45 | 44 | 1 | 0 |
| Small litmus programs | 8 | 8 | 0 | 0 |
| Programs that earlier versions of the checks verified wrongly | 55 | 30 | 25 | 0 |
| Total | 365 | 307 | 54 | 4 |

- No false negatives: Kani verifies none of the 229 programs with undefined behavior.
- No false positives: Kani reports an aliasing violation on none of the 136 programs without it.
- Of the 307 programs that agree, 185 fail: 150 with an aliasing violation (4 of them writes to
  read-only memory) and 35 with another of Kani's checks (invalid, misaligned, dangling or
  out-of-bounds pointers, double frees, overlapping copies). The other 122 verify. In 10 of the
  150, the report comes after the head of a loop with a contract and says that it may be a false
  alarm; all 10 programs have undefined behavior.
- The 4 other failures are programs without undefined behavior: 3 reach the unwinding bound, and 1
  fails one of its assertions, as it does without the checks.

The gaps behind the 54 "cannot check" results, in user terms (a program can hit more than one):

| Gap | Programs |
|---|---|
| Pointers of unknown origin: pointers without provenance, such as dangling ones, and pointer bytes copied in pieces or through integers | 10 |
| References or `Box`es that the checks cannot retag: nested too deeply in a value, after too many pointers, or in a slice or trait object passed by value | 14 |
| Calls that a function contract replaces | 9 |
| Pointers created from integers, where the result depends on the order in which Tree Borrows visits the exposed pointers | 7 |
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
verify-rust-std `f94155ef298` does not compile with Rust 1.102, the toolchain that the branch uses
since it merged upstream main, so these numbers stay those of `c156d5422`, measured on its own
toolchain.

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
where the checks follow the expected panic) and pointers of unknown origin (Ch6: 15). These runs
predate the branch's location of more `UnsafeCell` bytes and its tags for copied pointers and for
the pointers in constants (see "Software Design"), which were not measured on them. "Out of
memory" includes one Ch13 harness whose contract instrumentation ran out of memory before CBMC
started. Since `c156d5422`, only Ch6 was rerun with these limits: with the changes to large
unions and to the contract instrumentation, its two timeouts fail as "cannot check" in seconds (42
verified, 54 cannot check). With the open goto-instrument fix
[diffblue/cbmc#9141](https://github.com/diffblue/cbmc/pull/9141), Ch13's `check_to_str` gets
through its contract instrumentation in 2.6 GB, and CBMC then verifies it in 18 minutes and 26 GB,
beyond the limits above.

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

**Why footprints, and why a gate.** A footprint states what the caller's borrow state depends on:
through which pointer each access goes, and in which order. Its proof covers every borrow state
of the caller at once, so it composes with the callers' checks. A stub that misstates its
function's effect would hide undefined behavior in every caller, so by default a stub can find bugs
in its callers but never make one verify. The ungated mode lifts the gate only where the stub
soundness proof covers the call, and only where the compiler, the stub's own checks or kani-driver
check each of the theorem's hypotheses, failing closed otherwise. It is opt-in because the proof
does not cover every footprint yet, and because the mode rests on two premises that Kani does not
check.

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
- **When should footprint stubs verify by default?** Today a harness that relies on one is GATED
  unless the user opts into the ungated mode, which does not cover recursion, calls that the checks
  cannot follow or most combinations of items, keeps GATED every caller that stored a pointer in
  memory before the call, and rests on two premises that Kani does not check. *Proposal:* keep
  GATED as the default, and extend the ungated mode to recursion and to the other combinations as
  the stub soundness proof and its site checks cover them.
- **Is the automatic loop invariant precise enough?** Apart from the facts the compiler
  derives, it forgets the exact permission of every tag the loop touches; with footprints, the
  `kani::alias` predicates let users state more. *Proposal:* measure it on the loops of the
  verify-rust-std challenges.

## Implementation plan

The branch adds about 230,000 lines: 45,500 of code, 56,600 of tests and 128,100 of Verus proof
and its site checks. It would land as a series of PRs, each reviewable and testable on its own:

1. **The monitor and its Verus proof** (the monitor's files in `library/kani_core/src`, the proof
   in `library/kani_core/verus`), with a CI job that runs the proof. Nothing calls the monitor
   yet. Open as a draft, [#5120](https://github.com/model-checking/kani/pull/5120), with an earlier
   monitor and proof of 5 November; to be replaced by the branch's.
2. **The instrumentation** (`-Z aliasing-checks`): the MIR pass, the library wrappers, the driver
   changes, the user documentation and the tests (713 in `tests/expected/aliasing`, each also run
   under Miri with Tree Borrows). It needs a CBMC release with #9238.
3. **Contracts:** loop contracts (the loop-head abstraction and its checks, spec mode) and the
   handling of function contracts. Loop contracts need a CBMC release with #9392, and a check
   that the open CBMC issue [#9393](https://github.com/diffblue/cbmc/issues/9393) (writes through
   loaded pointers missing from inferred write sets) does not affect the monitor's state.
4. **Footprint contracts** (`-Z aliasing-footprints`), first without loops and recursion, then
   with them: the attribute and the generated pointer harness in the macros, the footprint
   actions of the MIR pass, the footprint model in `library/kani_core`, the GATED status and the
   ungated mode in `kani-driver`, the stub soundness proof and its site checks, and the tests (720
   in `tests/expected/aliasing-contracts`). They build on upstream PR #5337, which main has merged
   since.
5. **Follow-ups**, each with an issue: the gaps listed in "Current results", and `UNDETERMINED`.

## Out of scope / Future Improvements

- What fails closed today: the tags of pointers that a copy moves past its first 8 words, between
  words that do not line up, byte by byte or as bytes by a count that is not a constant, that
  atomic stores store, that a union with more than one field with bytes holds, or that are
  transmuted inside values that hold several pointers; the tags stored in the objects a loop with a
  contract may write, at its head; every tag stored in memory after a write of more than 64 bytes,
  or a copy, into a local whose first byte is in a union or an enum with several variants of more
  than 1 KiB; the `UnsafeCell` bytes of the referents listed in "Retags"; and pointers created from
  integers into an allocation with more exposed tags than exposure slots, or with more than 13
  trees. After the head of a loop with a contract, so do an exposure the slots cannot follow, a
  protector end while a slot may hold a tag of a tree that a pointer created from an integer
  started, and a retag into the tracked allocation through such a pointer or tree, or through the
  unknown tag while such a tree exists, after which every access fails closed.
- The next stage of footprint contracts: paths, `frees` of raw pointers, keeps of memory the
  function allocates (`new`), footprints that Kani computes (`auto`), and suggested footprints.
- The ungated mode for recursion, for calls through function pointers and `dyn`, for the
  combinations of items that it keeps GATED today, and for callers that stored a pointer into the
  call's allocations before the call.
- Predicates of the borrow state in contracts, as `kani::alias` provides them for loop invariants.
- Stacked Borrows as a second model, and running the checks on crates.io crates with
  `autoharness`.
