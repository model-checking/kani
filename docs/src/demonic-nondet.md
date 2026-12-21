# Demonic non-determinism in CBMC and Kani

CBMC and Kani use demonic non-determinism to prove some classes of program
properties more efficiently.
This document describes what we mean by "demonic non-determinism," how and why
CBMC and Kani use it, and the challenges it causes.

## What is demonic non-determinism?

When we seek to prove that a property holds for all possible values of some
object, a counterexample demonstrates the existence of at least one such
value that violates the property.
Other properties range across all objects or expressions of a particular kind.
For example, we want to prove that for all dereference expressions the underlying
pointer is valid.
For a counterexample to this property, it suffices to find one pointer that
cannot be safely dereferenced.

We can use this fact to track only a single pointer across an execution, chosen
non-deterministically, with assignments of the form:

```
global_pointer = if nondet { new_pointer_to_track } else { global_pointer };
```

We can now use `global_pointer` to describe properties such that the property
fails if `new_pointer_to_track` is invalid and `global_pointer` equals
`new_pointer_to_track`.
Note that this is "if," not "if and only if": there may also be some other
pointer `other_pointer` that is invalid at the time of the dereference, and the
back-end solver may resolve the non-determinism such that the property fails
because `global_pointer` equals `other_pointer`.

We call such use of non-determinism _demonic non-determinism_, because the SAT or
SMT solver resolves the non-deterministic choices such that a counterexample is
reported _if_ there exists a model such that the overall property fails.
Choosing non-deterministically is not the same as choosing randomly.
The solver does not pick one value and hope for the best: it considers every
possible resolution of the choices at once.
Tracking a single pointer at a time is therefore sound: if any pointer is invalid
when it is dereferenced, some resolution of the choices tracks that pointer, and
the solver finds the violation.

### An example

Consider this program, which frees two objects and then uses both of them.
The examples in this document are C-like pseudocode for the program after CBMC's
instrumentation.

```c
void foo() {
  int *p1 = malloc(sizeof(int));
  int *p2 = malloc(sizeof(int));

  free(p1);
  free(p2);

  *p1 = 1; // use after free
  *p2 = 2; // use after free
}
```

The instrumentation adds a global variable, `dead_ptr`, that holds at most one
freed pointer (a "demonic monitor"), and a non-deterministic choice at each
`free`:

```c
static void *dead_ptr = NULL; // the demonic monitor

void foo() {
  int *p1 = malloc(sizeof(int));
  int *p2 = malloc(sizeof(int));

  bool b1 = nondet_bool(); // demonic choice
  dead_ptr = b1 ? p1 : dead_ptr;
  free(p1);

  bool b2 = nondet_bool(); // demonic choice
  dead_ptr = b2 ? p2 : dead_ptr;
  free(p2);

  assert(!__CPROVER_same_object(p1, dead_ptr));
  *p1 = 1;
  assert(!__CPROVER_same_object(p2, dead_ptr));
  *p2 = 2;
}
```

The choices `b1` and `b2` are hidden inputs of the program.
With `n` such choices, the formula that the solver checks encodes all `2^n` ways
to resolve them.
Here there are four:

1. `b1 = false`, `b2 = false`: `dead_ptr` stays null, and no use is caught.
2. `b1 = false`, `b2 = true`: `dead_ptr` is `p2`, and the use of `p2` is caught.
3. `b1 = true`, `b2 = false`: `dead_ptr` is `p1`, and the use of `p1` is caught.
4. `b1 = true`, `b2 = true`: `dead_ptr` is `p1`, then `p2`, and the use of `p2`
   is caught.

The solver analyzes all of them, in no particular order (this is not a
depth-first or breadth-first search), so it finds a violation of each assertion.

In general, any property of the form "for all `x` in `{x1, ..., xn}`, `P(x)`" can
be checked by introducing a single non-deterministic variable `x` that ranges over
`{x1, ..., xn}`, instead of explicitly expanding it into `P(x1) && ... && P(xn)`.
This makes the encoding more compact and defers the reasoning to the SAT or SMT
solver.

## Why use demonic non-determinism?

For the above example, one way to avoid the non-determinism is to use an array
or map to track all pointers rather than non-deterministically choosing to track
a single one.
The encoding thereof, however, may be much more expensive.
See [cbmc#6506](https://github.com/diffblue/cbmc/pull/6506) for the performance
penalty of such a change from non-determinism to arrays.

## What are the disadvantages of demonic non-determinism?

### A single trace shows at most one violation of each kind

Any given model provided by the back-end SAT or SMT solver, that is, any single
trace, can only encode a violation of one property of the kind that the demonic
non-determinism is used for, even if multiple such properties are violated along
the same execution path.
In the example above, no resolution of `b1` and `b2` violates both assertions:
once `dead_ptr` holds `p2`, it no longer holds `p1`.

Whether a single trace can show several violations depends on the structure of
the program.
If each object is freed and then used before the next one is freed, one trace
can violate both assertions:

```c
void foo() {
  int *p1 = malloc(sizeof(int));
  int *p2 = malloc(sizeof(int));

  bool b1 = nondet_bool();
  dead_ptr = b1 ? p1 : dead_ptr;
  free(p1);
  assert(!__CPROVER_same_object(p1, dead_ptr));
  *p1 = 1;

  bool b2 = nondet_bool();
  dead_ptr = b2 ? p2 : dead_ptr;
  free(p2);
  assert(!__CPROVER_same_object(p2, dead_ptr));
  *p2 = 2;
}
```

Here, `b1 = true` and `b2 = true` violate both assertions along one trace.

This does not make verification unsound: the solver still finds at least one
violation of the property if one exists, and CBMC checks each assertion
separately, so every failing check is reported.
But two failing checks may come with two different traces.

### Assumptions do not work as expected

The checks of a demonic monitor only work as expected in an assertion context,
where they are implicitly quantified over all non-deterministic choices.
Assumptions that use them cannot accomplish what we would perhaps expect.
Say we wrap the check of the example above in a predicate:

```c
static void *dead_ptr = NULL;

bool pointer_not_dead(void *ptr) {
  return !__CPROVER_same_object(ptr, dead_ptr);
}

int main() {
  int *ptr = malloc(sizeof(int));
  bool alive = ptr != NULL;
  if (alive && nondet_bool()) {
    dead_ptr = nondet_bool() ? ptr : dead_ptr;
    free(ptr);
    alive = false;
  }
  // Here `ptr` is either alive or dead, depending on the result of `malloc` and
  // a non-deterministic choice.

  // Try to restrict the analysis to the paths where `ptr` was not freed.
  __CPROVER_assume(pointer_not_dead(ptr));
  assert(pointer_not_dead(ptr)); // passes
  assert(alive);                 // fails
  *ptr = 0;
}
```

The assumption does not force the path where `alive` is true.
All it does is force the demonic monitor not to track the deallocation of `ptr`.
So `assert(alive)` still fails, on the path where `ptr` was freed without being
tracked.
Worse, the assumption is unsound: once the monitor is forced not to look at an
object, every later violation that involves that object is missed.
The monitor's check of the dereference in the last line passes too, even on the
path where `ptr` was freed.

In general, an `assume` statement with the condition "the single global variable
does not hold the pointer to be dereferenced" does not guarantee that the
subsequent dereference is safe: the solver can resolve the non-deterministic
choices such that the address of the dead object was never assigned to the
global variable.

### Modular verification

This is a problem for modular verification, where we need to assume that the
given preconditions hold.
For example, when Kani checks a function contract, it assumes the function's
preconditions.
Such assumed preconditions are not preceded by an assertion, so a precondition
that relies on a demonic monitor would effectively assume that none of the
pointers involved in it are tracked by the solver.

## Where do CBMC and Kani use demonic non-determinism?

### Objects that go out of scope or are freed

CBMC uses demonic non-determinism to track objects that go out of scope.
It uses a single global variable, `__CPROVER_dead_object`, initialized to the null
pointer, to store the address of an object going out of scope:

```c
__CPROVER_dead_object = nondet ? &object_leaving_scope : __CPROVER_dead_object;
```

Upon a pointer dereference, CBMC then checks whether the pointer being
dereferenced has the same (address) value as the value held in that global
variable.
If that is true, then a dead object (one that has gone out of scope) is being
accessed, which is undefined behavior, and the property check fails.
CBMC tracks freed heap objects the same way: its model of `free`
non-deterministically records the freed pointer in `__CPROVER_deallocated`.

A single global variable can only track a single object.
The non-deterministic assignment leaves the choice of which object to track to
the solver.
This is sound even in the presence of multiple dead objects (and, possibly,
multiple invalid pointers), because the solver reports a counterexample if any
resolution of the choices leads to undefined behavior.

Kani relies on this to check accesses to local variables after their storage
has ended: it translates MIR's `StorageLive` and `StorageDead` statements so
that CBMC's dead-object tracking catches them.
See the comment on `StorageLive` and `StorageDead` in
`kani-compiler/src/codegen_cprover_gotoc/codegen/statement.rs` for details.

### Uninitialized-memory checks

Kani's uninitialized-memory checks (`-Z uninit-checks`) use the same idea.
Instead of keeping the initialization state of every byte, Kani tracks the state
of a single byte.
At the start of each harness, it picks the tracked object and offset with
`kani::any()`.
Reads and writes check or update the tracked state only when they touch that
byte, and a copy may move the tracking to the copy's destination, again by a
non-deterministic choice.
See `MemoryInitializationState` in `library/kani_core/src/mem_init.rs`.

For the reasons above, these checks are assertions that are not followed by an
assumption (see `UninitPass` in `kani-compiler/src/kani_middle/transform/mod.rs`).
Assuming that memory is initialized after such a check would only tell the solver
not to track that byte, so it would hide later violations instead of excluding
the executions that cause them.
