# The contract clause effect check

Kani evaluates the clauses of function contracts and the expressions of loop contracts as part of the program that it verifies.
A clause that changes the state of the program can make verification unsound: the caller of a verified stub sees a state that the real function never produces, and an invariant with an effect changes the loop that it describes ([#3213](https://github.com/model-checking/kani/issues/3213)).
This page describes how Kani checks that clauses have no effects, and what the check assumes.
For the rules that users see, see [What a contract clause may do](./reference/experimental/contracts.md#what-a-contract-clause-may-do).

## What the check enforces

A clause evaluation must:

- leave every byte of every object that existed when it started with the value that it had then;
- not deallocate an object that existed when it started;
- not call foreign code or run inline assembly, whose effects Kani cannot see;
- not assume a condition that may not hold;
- not panic.

The first rule is observational: a clause may write an object that existed before it, if the object has its original value when the clause ends.
So `RefCell::borrow`, `Rc::clone` and `Cell` writes that the clause undoes are allowed.

The check applies to every evaluation:

| Clause | Where Kani evaluates it |
|---|---|
| `requires` | Before the body in a check, before the replacement in a stub |
| `ensures`, `old` | After the body, or after the replacement. `old` before the body |
| `modifies` targets | Before the body, or before the replacement |
| `panics_if`, `panics_only_if` | Before the body |
| `loop_invariant` | By the loop contract instrumentation, and in the first iteration of a loop with `prev` |
| `on_entry`, `prev` | Before the loop, and for `prev` at the start of each iteration |
| `loop_modifies`, `loop_decreases` | Where the loop contract binds them, before the loop |

The code that a clause runs is part of the evaluation: the functions that it calls, the contracts and the replacements of the functions with contracts that it calls, including the havoc of their `modifies` targets (`kani::internal::write_any`), and the drop glue of its temporaries.

## How it works

### The brackets

The contract macros evaluate every clause between `kani::internal::enter_contract_clause` and `kani::internal::exit_contract_clause`, which keep `CONTRACT_CLAUSE_DEPTH` (`__CPROVER_kani_contract_clause_depth`).
The depth is nonzero during an evaluation, and an evaluation inside another one is nested.
At the end of the clause, after its temporaries are dropped, the macros call `kani::internal::clause_effects_check(value)`, which checks the evaluation and returns the value of the clause.

Function contracts use a guard, `ContractClauseGuard`, whose drop calls `exit_contract_clause`.
The macros mark the guard as done once the clause has produced its value, and a guard dropped before that fails verification.
The locals that the brackets declare around the tokens of a clause, such as the guard and the value of the clause, have mixed-site hygiene (`clause_local`): the clause, and the macros that it calls, cannot name them, so a clause cannot mark its own guard as done.
Loop contracts call `enter_contract_clause` and `exit_contract_clause` directly.
Their expressions are often in the body of a loop with a contract, where a value with drop glue makes the loop contract instrumentation of CBMC very costly.
The loop invariant is evaluated in a closure, which ends with the check. `run_loop_contract_fn` calls the closure and checks again, so that a `return` from the closure also ends at a check.

The macros also reject at compile time a `return`, a `?` or a `break` or `continue` that leaves a clause (`library/kani_macros/src/sysroot/early_exit.rs`).
Such an exit would skip the end of the evaluation ([#5364](https://github.com/model-checking/kani/issues/5364)).
The check is syntactic, so it cannot see an exit that a user macro produces.
For a macro call, it parses the arguments as expressions, with the syntax of `matches!` (an expression and a pattern with a guard), or with the syntax of `vec![value; count]`.
It leaves the arguments of other macro calls to the backstops, since a scan of their tokens cannot tell a `return` or a `?` in a closure from one that leaves the clause.
There are two backstops:

- For function contracts, the guard: dropping it before the clause produced its value fails verification.
- For the brackets without a guard, two checks:
  - The loop contract macros type-check each expression of `on_entry`, `prev` and `loop_decreases` as the body of an `Fn` closure, and the targets of `loop_modifies` as the body of an `FnMut` closure, since a target may borrow mutably, in a branch that never runs (`reject_moves`, `reject_moves_mut`). A `break` or `continue`, also one that a macro hides, cannot leave a closure, so it fails to compile. The invariant itself is a closure.
  - `ClauseEffectPass` rejects at compile time a region that contains a `Return`, jumps back to the block that starts it, or reaches a block with other nested evaluations open than on another path (`reject_early_exit`). The contract macros nest brackets inline when a clause contains a loop with a loop contract: e.g. the loop contract macros evaluate the `loop_decreases` and `on_entry` of a loop in a `requires` clause in the body that contains the loop. The region of the outer evaluation goes through the nested brackets, matching each with its end, up to its own end (`region_from`), so that the code after a nested bracket is part of it. Nested evaluations through calls are in other bodies. This check does not depend on the shape of the expressions, but it cannot see an exit that leads to code that never returns, such as an infinite loop.

  Without these, an exit would skip the check, and it would leave the depth raised, so that every later evaluation of the harness would be nested and check nothing.

The closures also make the borrow checker reject a move out of a variable of the program, such as `on_entry({ core::mem::forget(d); 0 })`, a target `{ core::mem::forget(d); &x }`, or a function contract clause `requires(self.into_raw() != 0)`, which changes no byte but removes the drop of the variable. Optimized MIR may not show such a move. The clauses of function contracts are wrapped in `FnOnce` closures (not `Fn`), so the function contract macros also type-check each clause expression (`requires`, `panics_if`, `panics_only_if`, `old` arguments, and `modifies` targets) in a dead `FnMut` closure (`reject_moves`).

### Saved values

`old`, `on_entry` and `prev` save values that the program does not have. The evaluation that creates a value is checked, but its destructor would run later, outside of any evaluation. So these values are never dropped: they leak, as they never exist when the program runs. The contract macros keep the values of `old` in a `ManuallyDrop` (`kani::internal::keep_saved_value`), so that a `move` postcondition closure cannot drop them either, and the pass removes the drops of the variables of `on_entry` and `prev` (`leak_saved_values`). Running the destructor in an evaluation of its own would not work: that evaluation did not allocate the memory that the value owns, so freeing it would be reported.

A side effect: with `--cbmc-args --memory-leak-check`, a saved value that owns heap memory, such as `old(v.clone())` of a `Vec`, is reported as memory that is never freed.

The pass recognizes the variables of saved values (`remember_kani_internal_*`, `__kani_onentry_var*`, `__kani_prev_var*`) by the expansion of a Kani attribute macro that declares them (`saved_values`), not by the name alone, which user code can spell. The pass also treats direct writes to them in a region as writes to memory that the evaluation created.

The other values that an evaluation creates must be dropped in it, so that their destructors are checked: a value or a temporary that outlives the bracket would be dropped later, outside of any evaluation.
A `let` keeps alive the temporaries that its initializer borrows in an extending position (e.g. `let b = (&i, &Noisy);`), so the loop contract macros do not bind the values that the loop contract pass and codegen use in that way:

- The saved value of `on_entry(e)` and `prev(e)` is `(e).clone()`, not `e.clone()`, so that `on_entry(&n)` saves a copy of the reference rather than a clone of `n` that the `let` keeps alive.
- The binding of `loop_modifies` (`kani_loop_modifies`) is assigned in the bracket, not initialized: an assignment keeps no temporary alive, so a temporary that a target creates is dropped in the evaluation. A target that borrows such a temporary would not exist during the loop, so the macros use the binding after the assignment, and the borrow checker rejects the target (E0716).
- The binding of `loop_decreases` (`kani_loop_decreases`) is in a block of the bracket, so that it and the temporaries that it keeps alive are dropped in the evaluation. Codegen uses the right-hand side of its assignment, not the binding.

### The state

The check keeps a few scalar globals, which codegen creates (see `ClauseHook` in `kani-compiler/src/codegen_cprover_gotoc/overrides/hooks.rs`):

- `__CPROVER_kani_clause_tracked_depth`: the depth of the evaluation that the check tracks, or 0 if it tracks none;
- `__CPROVER_kani_clause_target`: the object that the tracked evaluation tracks;
- `__CPROVER_kani_clause_target_owned`: whether the evaluation created that object;
- `__CPROVER_kani_clause_tracking`, `__CPROVER_kani_clause_tracked` and `__CPROVER_kani_clause_tracked_value`: whether the evaluation saved a byte of the object, its address and its value.

The check tracks one evaluation at a time.
When an evaluation starts and the check tracks none, it chooses nondeterministically whether to track this one, at any depth, and then the object, also nondeterministically.
The first write to that object, if the evaluation did not create it, saves one byte of the object, also chosen nondeterministically, before the write changes it.
At the end of the tracked evaluation, `clause_effects_check` asserts that this byte has its saved value.
A deallocation during the tracked evaluation asserts that the object is not the tracked object, or that the evaluation created it.
The evaluations nested in the tracked one are part of it: their writes and deallocations count against its object, and the objects that they create are its own.

An evaluation nested in another one is checked against the objects and bytes that existed when it started, including the objects that the outer evaluation created before it.
Nested evaluations happen whenever a clause calls code that evaluates clauses: a function with a loop contract (its `on_entry`, `prev`, `loop_modifies`, `loop_decreases` and invariant), or a function replaced by its contract (its `requires`, `ensures` and `modifies`).
Checking only the outermost evaluation would miss the effect of a nested one on an object that the outer evaluation created, such as a local of a function that the outer clause calls, and on an object that the outer evaluation restores afterwards.
Both change the value that the outer clause computes, since the program without contracts never runs the nested clause.

This is demonic non-determinism (see [Demonic non-determinism](./demonic-nondet.md)).
The solver considers every choice of evaluation, object and byte.
If some evaluation leaves some byte of some object that existed when it started changed, some choice tracks that evaluation and that byte, and the assertion fails for it.
A per-object or per-byte table would be more direct, but CBMC encodes a table indexed by object as an array of `2^object-bits` entries, which is far more costly.

The state is written only in functions whose names start with `__VERIFIER_` (`__VERIFIER_kani_enter_contract_clause`, `__VERIFIER_kani_clause_mark_owned`, ...), which the contract instrumentation of CBMC (DFCC) does not instrument.
So these writes are not checked against the frame of the function under contract.
The `__CPROVER_` prefix keeps `--nondet-static` from havocking the state.

### The check only asserts

The check never assumes anything about the program.
Its only assumption bounds the offset of the saved byte, a fresh value, by the size of the object, which always leaves a choice.
Every choice that it makes is demonic, so an assumption that mentions the chosen object would restrict the executions to those where the solver chose a particular object, and hide the other failures (see "Assumptions do not work as expected" in [Demonic non-determinism](./demonic-nondet.md)).
For the same reason, Kani does not assume that a clause is defined or pure.
In particular, the clauses of a verified stub are checked in the caller, and a failure there is a failure of the caller's harness.
A `kani::assume` that a clause runs becomes an assertion of class `contract_clause`, since an assumption there would remove executions of the program.
This includes the assumptions of the Kani library that check a user predicate: `kani::any_where`, `kani::assume_safe`, and the assumptions of a derived `Arbitrary` with `#[safety_constraint]`, which is in the user's crate. A predicate may never hold, or depend on the state, and then remove executions. Only the `Arbitrary` and `BoundedArbitrary` implementations of the Kani library and its value generators are exempt (`fresh_value_assumption` in `hooks.rs`): they constrain a fresh value with a fixed condition that some value satisfies. Some of them assume through `kani::any_where`: a call of `any_where` is exempt when its predicate is a closure that one of these functions defines.
The contract macros assume the preconditions and postconditions themselves with `kani::internal::contract_assume`, which is not checked.

### The instrumentation

`ClauseEffectPass` (`kani-compiler/src/kani_middle/transform/clause_effects.rs`) is a global pass.
It runs after the passes that add instrumentation, so that their code is checked too.
It runs with or without `-Z function-contracts` and `-Z loop-contracts`, since Kani evaluates clauses without them: it asserts the contracts of the functions that a harness calls by default, and the loop contract macros evaluate the expressions of `on_entry`, `prev`, `loop_modifies` and `loop_decreases` in the function.
A harness that does not reach `enter_contract_clause` evaluates no clause, so the pass returns before it looks at the bodies, unless an earlier harness of the codegen unit found clause regions in a body that this harness reaches (the fast path may have removed their bracket).

1. It finds the *clause regions* of each body: the blocks from the call that starts an evaluation to the end of the evaluation.
2. It computes the *clause code*: the functions that the regions reach in the call graph.
   If any of them makes an indirect call, through a function pointer or a trait object, including the drop of a trait object, the clause code also includes every function that some code can call indirectly (`CallGraph::indirect_targets`).
3. It instruments the clause code, and the regions of the other bodies:
   - `clause_mark_owned` on the objects that the evaluation creates: the address-taken locals when their storage starts, the address-taken arguments and the locals without storage markers at function entry, and the result of every allocation;
   - `clause_write` before every write through a pointer, every intrinsic that writes memory, and, in a region, every write to a local that may exist before the region starts;
   - `clause_dealloc` before every deallocation;
   - `clause_forbid` before inline assembly, calls to foreign functions, except the allocator functions and `memcmp`, `bcmp`, `strlen` and `memchr`, and calls through a function pointer with a foreign ABI, which may point to a foreign function. A foreign function is classified by the symbol that it links to, not by its Rust name, which `#[link_name]` can change, and a symbol that a Rust function of the crate defines is never allowed: the call runs that body, which the pass does not see from the call. A function pointer to a foreign declaration of the Rust ABI, such as the hooks of `getrandom` or `critical-section`, runs the Rust body that defines its symbol: so when the clause code makes an indirect call, the Rust functions of the crate that give their symbol (`#[no_mangle]`, `#[export_name]`) are clause code too.
   - Codegen also records every foreign function that the harness takes as a function pointer, with a cast or in a constant (`codegen_foreign_fn_pointer`), and every call through a function pointer of the Rust ABI in code that may run in an evaluation fails if the pointer is one of them (`codegen_clause_fn_ptr_check`). A foreign declaration of any ABI may link to a CBMC built-in (`memset`, `posix_memalign`) or to a function of `kani_lib.c` (`__rust_dealloc`), whose code the pass cannot instrument, and a call through a pointer of the Rust ABI escapes both the check of direct calls and the rule for foreign ABIs. The check compares addresses, so the pointer keeps the address of the function: it is equal to the same function taken by C code, or as the Rust function that defines its symbol, and a comparison of function pointers in the program takes the same branch as when the program runs. The check is a call to a function that codegen defines once all the code of the harness is generated, when all the recorded functions are known. A foreign declaration whose symbol a Rust function of the crate defines is not recorded, since its body is clause code. The rule for foreign ABIs stays, since C code may give a pointer to a C function that Rust never takes.

   A write to a local of a function of the clause code needs no check: such a function was called by the evaluation, so its frame is newer than the evaluation.
   All these calls do nothing outside of an evaluation, and codegen guards them with the depth.
4. It tells codegen which blocks may run in an evaluation (`ClauseCode`).

Codegen inlines the code of a quantifier predicate (`kani::forall!`, `kani::exists!`) into the quantified expression, which cannot contain the calls of the instrumentation.
So the pass inserts nothing in that code: it reports an effect there as a compile error, and omits the marks of the objects that the evaluation creates.
The quantified expression keeps the value of the predicate, but not the checks of its code: a panic or an assumption (see the definedness below).
So in code that may run in an evaluation, codegen also calls the predicate on a nondeterministic value of the range before the quantified expression (`codegen_quantifier_definedness`), where these checks apply, if the predicate has an assertion, an assumption or a call.
The call changes no memory of the program, since the pass rejects the effects of that code.

The harnesses of a codegen unit share the bodies, so the pass processes each body once and keeps what the next harnesses need (`ClauseState`).

### The fast path

A region is *trivial* if it calls only Kani hooks and functions with an empty body, such as the function to which the loop contract macros pass the binding of `loop_decreases`, and writes no memory that may exist before it.
The test is syntactic, not an analysis.
It looks through the closures that a region calls through `kani::internal::apply_closure` or `Fn::call`, to a depth of two.
A trivial region cannot change the state of the program, so the pass removes its check.
For a bracket of the loop contract macros, the pass also removes the calls to `enter_contract_clause` and `exit_contract_clause`, so that the code is the same as without the check.
These calls in the body of a loop without `loop_modifies` make the loop assigns inference of CBMC imprecise.
Codegen still knows that such a region only runs in an evaluation (`ClauseCode::always_contains`).

### Definedness

In code that may run in an evaluation, codegen generates two assertions for each panic check (`codegen_panic_in_clause_code` in `kani-compiler/src/codegen_cprover_gotoc/codegen/assert.rs`):

- `cond || depth == 0`, of class `contract_clause`, with the message `contract clause panics: ...`;
- `cond || depth != 0`, the usual panic check, which applies outside of an evaluation.

So a panic in a clause is never assumed away by `--prove-safety-only`, never permitted by `panics_if` or `panics_only_if`, and never the expected panic of a `#[kani::should_panic]` harness, which only accepts failures of class `panic`.

## What the check trusts

- The Kani library.
  The pass does not instrument the functions of Kani that keep the state of the verification: the hooks, the models of the contract state and of this check, and the models of the memory initialization and validity checks (`skip_body`).
  Their writes are not effects of the program.
  The pass recognizes these functions, and the brackets of the evaluations, by their definition in the crate of the Kani library (`KaniLibrary`), as codegen does for the hooks: a function of another crate with the `kanitool::fn_marker` or the path of a Kani function is an ordinary function, whose body the pass instruments.
- The classification of the intrinsics, the MIR statements and the MIR terminators in the pass.
  Each match is exhaustive, so a new variant does not compile until it is classified.
- The classification of the foreign functions: the allocator functions, and the four C functions above, which only read memory.
  An allocator function counts only if its declaration has the pointer types of its signature: the instrumentation tracks the object of a pointer, so a call of a declaration with other types, such as `fn free(ptr: usize)`, is forbidden in a clause like the call of any other foreign function.
- The Rust functions of the local crate that give their symbol. **Known limit:** a symbol that a Rust function of another crate defines with `#[no_mangle]` or `#[export_name]` is not detected, neither for a direct call of an allowlisted foreign function that links to it, nor for a call through a pointer to a foreign declaration of the Rust ABI that links to it. That body runs uninstrumented.
- The call graph of reachability.
  A function that a clause reaches but that the call graph misses is not instrumented.
  The pass adds every indirect call target as soon as the clause code makes one indirect call.
- That every allocation goes through `__rust_alloc`, `__rust_alloc_zeroed`, `__rust_realloc`, `exchange_malloc`, `malloc`, `calloc` or `realloc`.
  A missed allocation makes the check report a false failure, not miss one.
- The shape of the code that the contract macros generate, which the pass and the loop contract pass match.
  The loop contract pass does not move the locals of a bracket to the loop head, and the pass treats the saved values, which only the macros write, as part of the evaluation.
- That a move out of a variable of the program in a loop contract expression is rejected by the borrow checker (see the brackets above). A zero-sized value whose type has a destructor is the reason this check is not in MIR: its moves leave no trace there.
- That the brackets without a guard come from the contract macros, whose expressions are all type-checked in closures. **Known limit:** for brackets written by hand with `kani::internal` (`#[doc(hidden)]`), the MIR check misses an exit into code that never returns, such as an infinite loop: the region reaches neither a `Return` nor the start of the evaluation.
- That a pointer of the Rust ABI to C code points to a function that Rust code takes as a pointer, which codegen records. A pointer to another C function that C code gives and that Rust transmutes to the Rust ABI, which is undefined behavior, is not caught.

## Updating Kani

On a toolchain upgrade:

- A new variant of `Intrinsic` fails to compile in `terminator_ops`.
  Classify it with the indices of the pointer arguments that it writes through.
  If unsure, list the pointer arguments: a false failure is better than a missed effect.
- A new MIR statement, terminator or rvalue kind fails to compile in `statement_ops`, `terminator_ops`, `trivial_blocks` or `region_callees`.
  Classify a construct that writes memory as a write, and one whose effects Kani cannot see as forbidden.
- A new allocator shim or marker that the standard library calls makes every clause that allocates fail with `contract clause calls the foreign function`.
  Add it to the match of foreign functions in `terminator_ops`.

On a change to the contract macros, keep the bracket shape that `find_regions` and `bracket_exit` match, and run the tests in `tests/expected/function-contract/side-effects`, `tests/expected/loop-contract/side-effects`, `tests/ui/function-contracts/early-exit`, `tests/ui/function-contracts/clause-effects`, `tests/ui/loop-contract-attributes/early-exit` and `tests/ui/loop-contract-attributes/clause-effects`.
