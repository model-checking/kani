# Contracts

Consider the following example:

```rust
fn gcd(mut max: u8, mut min: u8) -> u8 {
    if min > max {
        std::mem::swap(&mut max, &mut min);
    }

    let rest = max % min;
    if rest == 0 { min } else { gcd(min, rest) }
}
```
Let's assume we want to verify some code that calls `gcd`.
In the [worst case](https://en.wikipedia.org/wiki/Euclidean_algorithm#Worst-case), the number of steps (recursions) in `gcd` approaches 1.5 times the number of bits needed to represent the input numbers. 
So, for two large 64-bit numbers, a single call to `gcd` can take almost 96 iterations.
It would be very expensive for Kani to unroll each of these iterations and then perform symbolic execution.

Instead, we can write *contracts* with guarantees about `gcd`'s behavior.
Once Kani verifies that `gcd`'s contracts are correct, it can replace each invocation of `gcd` with its contracts, which reduces verification time for `gcd`'s callers.
For example, perhaps we want to ensure that the returned `result` does indeed divide both `max` and `min`.
In that case, we could write contracts like these:

```rust
#[kani::requires(min != 0 && max != 0)]
#[kani::ensures(|result| *result != 0 && max % *result == 0 && min % *result == 0)]
fn gcd(mut max: u8, mut min: u8) -> u8 { ... }
```

Since `gcd` performs `max % min` (and perhaps swaps those values), passing zero as an argument could cause a division by zero.
The `requires` contract tells Kani to restrict the range of nondeterministic inputs to nonzero ones so that we don't run into this error.
The `ensures` contract is what actually checks that the result is a correct divisor for the inputs.

Then, we would write a harness to *verify* those contracts, like so:

```rust
#[kani::proof_for_contract(gcd)]
fn check_gcd() {
    let max: u8 = kani::any();
    let min: u8 = kani::any();
    gcd(max, min);
}
```

and verify it by running `kani -Z function-contracts`.

Once Kani verifies the contracts, we can use Kani's [stubbing feature](stubbing.md) to replace all invocations to `gcd` with its contracts, for instance:

```rust
// Assume foo() invokes gcd().
// By using stub_verified, we tell Kani to replace 
// invocations of gcd() with its verified contracts.
#[kani::proof]
#[kani::stub_verified(gcd)]
fn check_foo() {
    let x: u8 = kani::any();
    foo(x);
}
```
By leveraging the stubbing feature, we can replace the (expensive) `gcd` call with a *verified abstraction* of its behavior, greatly reducing verification time for `foo`.

> **Note:** On the CBMC backend, a verified stub generates a nondeterministic
> pointer for a thin raw pointer return and one per field for a tuple of thin raw
> pointers. In other cases, the stub uses `kani::any()`.
>
> A postcondition with only `kani::mem::can_dereference(*r)` or
> `kani::mem::can_write(*r)` is insufficient because the generated pointer may
> point to unallocated memory, where these predicates fail verification
> ([#2690](https://github.com/model-checking/kani/issues/2690)). Use
> `kani::mem::same_allocation(*r, p) && kani::mem::can_dereference(*r)`, with
> `p` pointing into a live allocation. A verified stub cannot replace a function
> that returns a pointer to a fresh allocation.
>
> If the `kani::Arbitrary` implementation for the return type calls the stubbed
> function, the stub re-enters itself and the recursion never terminates. Kani
> reports this as a compile-time error naming the call path. To fix it, derive
> `Arbitrary` (which generates field-by-field values without calling user
> functions), or avoid calling the stubbed function from the `Arbitrary`
> implementation.

Contracts can also state when a function is allowed to panic.
For example, `#[kani::panics_if(max == 0 || min == 0)]` would say that `gcd` panics if and only if one of its arguments is zero, instead of excluding those inputs with `requires`.
`#[kani::panics_only_if(cond)]` states the only condition under which a function may panic, without requiring it to.
Kani still checks for undefined behavior on the panicking inputs, and callers of a verified stub have to account for the panic.
See the `contracts` module documentation for details.

There is far more to learn about contracts.
We highly recommend reading our [blog post about contracts](https://model-checking.github.io/kani-verifier-blog/2024/01/29/function-contracts.html) (from which this `gcd` example is taken). We also recommend looking at the `contracts` module in our [documentation](../../crates/index.md).

## What a contract clause may do

Kani evaluates the clauses of a contract while it checks the contract and while it uses the contract as a verified stub.
A clause must therefore describe the state of the program without changing it.
This applies to every clause: `requires`, `ensures` (including the expressions in `old`), the targets of `modifies`, `panics_if` and `panics_only_if`.
It also applies to the code that a clause runs: the functions that it calls, the clauses and the replacements of the functions with contracts that it calls, and the drop glue of its temporaries.
A clause that Kani evaluates while it evaluates another one, such as the precondition of a function replaced by its contract, or a loop contract expression in a function that a clause calls, follows the same rules on its own: it must leave the memory that existed when it started unchanged, including the memory that the other clause allocated.

A clause may:

- read any memory;
- allocate memory, write it and free it;
- create and drop values, for example a `Vec` or a `String`;
- write memory that existed before the clause, if it restores the value before the clause ends.
  For example, `RefCell::borrow` and `Rc::clone` write a counter and restore it when their result is dropped.
- create nondeterministic values with `kani::any()`, for types whose `Arbitrary` implementation comes from Kani or is derived without `#[safety_constraint]`.

Kani checks at run time that a clause does none of the following:

| Effect of the clause | Failure |
|---|---|
| A write to memory that existed before the clause, without the original value at the end | `contract clause changes memory that it did not allocate` |
| A deallocation of memory that the clause did not allocate | `contract clause deallocates memory that it did not allocate` |
| A call to a foreign function, such as a C function | ``contract clause calls the foreign function `f` `` |
| A call through a function pointer with a foreign ABI, such as `extern "C" fn` | `contract clause calls a function pointer with a foreign ABI, which may point to a foreign function` |
| Inline assembly | `contract clause runs inline assembly` |
| A `kani::assume` whose condition does not always hold | `contract clause assumes a condition that does not always hold` |
| A panic | `contract clause panics: ...` |

These checks have the property class `contract_clause`.
`kani::any_where` and a derived `Arbitrary` with `#[safety_constraint]` assume a user predicate, which may never hold, so they count as assumptions in a clause.
Use `kani::any()` and handle the values that don't satisfy the predicate instead.
For example, to compare one element of a slice before and after the call, write `old({ let i: usize = kani::any(); (s.get(i).copied(), i) })` and check the element only if it is `Some`.
Kani allows a few foreign functions that only read memory: `memcmp`, `bcmp`, `strlen` and `memchr`, and the allocator functions.

A clause must also be defined on every input on which Kani evaluates it.
A panic in a clause, such as an arithmetic overflow or an index out of bounds, fails verification.
This also holds with `--prove-safety-only`, which otherwise assumes that the program does not panic.
Such a panic is never the panic that `panics_if` or `panics_only_if` permit, and it is never the expected panic of a `#[kani::should_panic]` harness.
For example, `#[kani::requires(100 / y > 1)]` fails for `y == 0`.
Write `#[kani::requires(y != 0 && 100 / y > 1)]` instead.

A clause must produce its value.
Kani rejects at compile time a `return`, a `?` or a `break` or `continue` that leaves the clause:

```text
error: the `?` operator cannot be used in a `requires` clause
 --> src/lib.rs:5:27
  |
5 | #[kani::requires(helper(x)? > 0)]
  |                           ^
  |
  = help: a contract clause must evaluate to a value. For a fallible helper, write e.g. `matches!(helper(x), Some(v) if v > 0)` or `helper(x).is_some_and(|v| v > 0)`
```

These expressions are allowed inside a closure of the clause, and a `break` or `continue` may target a loop or a labeled block inside the clause.

Kani also rejects at compile time an effect in the predicate of a quantifier (`kani::forall!`, `kani::exists!`) in a clause, since it cannot check the code of a quantifier at run time.
The predicate must also be defined, and must not assume, for every value of its range, whether or not the quantifier needs that value: for example, `kani::forall!(|i in (0, 2)| 10 / x > i)` fails for `x == 0`.

To rewrite a clause that Kani rejects:

- Replace `?` and `return` with a combinator or a pattern, such as `helper(x).is_some_and(|v| v > 0)`, or move the logic into a helper function that returns a `bool`.
- Compute on a copy instead of the original value.
  For example, write `{ let mut c = v.clone(); c.sort(); c == *v }` instead of sorting `v`.
- Save plain values in `old`, not handles to shared state.
  `old(v.clone())` on an `Rc` keeps the reference count raised while the body runs, which the body can observe, so it fails.
  Write `old(**v)` or `old((**v).clone())` instead.
- Guard the operations that can panic, as in `y != 0 && 100 / y > 1`.
- Do not call foreign functions in a clause.
  Write the property in Rust instead.

The values that `old` saves are never dropped, since the program does not have them.
With `--cbmc-args --memory-leak-check`, a saved value that owns heap memory is reported as never freed.

See the [developer documentation](../../contract-clause-effects.md) for how the check works and what it assumes.

## Shaping arithmetic specifications

Consider a duration represented by a pair `(c, n)` of `i16` centuries and `u64` nanoseconds.
Let `K` be the number of nanoseconds in a century. For normalized inputs (`na, nb < K`),
these two postconditions on the result of a lexicographic comparison are equivalent:

| Compare two totals with `ta.cmp(&tb)` | Compare their difference with `delta.cmp(&0)` |
| --- | --- |
| `ta = i128::from(ca) * K + i128::from(na)`<br>`tb = i128::from(cb) * K + i128::from(nb)` | `delta = (i128::from(ca) - i128::from(cb)) * K + (i128::from(na) - i128::from(nb))` |

In the measurements reported in [issue #5447](https://github.com/model-checking/kani/issues/5447),
the comparison with two products timed out with CaDiCaL, while the comparison with one product verified.
The following harness checks all three orderings:

```rust
const K: i128 = 36_525 * 86_400 * 1_000_000_000;

#[kani::proof]
fn order_one_product() {
    let (ca, na): (i16, u64) = kani::any();
    let (cb, nb): (i16, u64) = kani::any();
    kani::assume(i128::from(na) < K && i128::from(nb) < K);

    let delta = (i128::from(ca) - i128::from(cb)) * K + (i128::from(na) - i128::from(nb));
    assert_eq!((ca, na).cmp(&(cb, nb)), delta.cmp(&0));
}
```

Normalization makes the nanosecond difference smaller than one century in magnitude, so it decides the
order only when the centuries agree. Widen each operand before subtracting. Two `i16` centuries can
differ by 65,535, and subtracting two `u64` nanosecond fields can give a negative value.
Every intermediate fits in `i128`, since even the final difference has magnitude below `65_536 * K`.

### Specify saturating addition by fields

For normalized inputs, let `s = na + nb` (at most `2 * (K - 1)`, which fits in `u64`).
Carry one century if `s >= K`. Add the two century fields and this carry in `i32` to obtain `c`.
The postcondition specifies the returned pair in three cases:

| Condition | Returned centuries | Returned nanoseconds |
| --- | --- | --- |
| `c < i16::MIN as i32` | `i16::MIN` | `0` |
| `c > i16::MAX as i32` | `i16::MAX` | `K - 1` |
| Otherwise | `c as i16` | `s - K` if there was a carry, otherwise `s` |

A caller chaining addition and subtraction can use the returned fields directly. For example, in the
unsaturated carry case, adding `K` to the returned nanoseconds recovers `s`. The caller can reason
with comparisons and additions without rebuilding totals or multiplying two symbolic results returned
by verified callees. Issue #5447 reports that the field-based addition contract verified where the
total-nanosecond contract timed out.

### Isolate a quotient/remainder identity

Reconstructing a duration from its total can still be expensive. Its contract may need to establish
that the Euclidean quotient (centuries) times `K`, plus the remainder (nanoseconds), recovers the input.
One technique to try is to isolate the identity in a helper. This smaller example uses an unsigned
byte and a divisor of ten:

```rust
#[kani::ensures(|r| r.1 < 10 && u16::from(r.0) * 10 + u16::from(r.1) == u16::from(x))]
fn split(x: u8) -> (u8, u8) {
    (x / 10, x % 10)
}

#[kani::proof_for_contract(split)]
fn check_split() {
    split(kani::any());
}

#[kani::proof]
#[kani::stub_verified(split)]
fn check_reconstruction() {
    let x: u8 = kani::any();
    let (q, r) = split(x);
    assert_eq!(u16::from(q) * 10 + u16::from(r), u16::from(x));
}
```

The first harness checks the helper's contract. The second uses that guarantee without expanding the
division and remainder in the caller. Decomposition still requires proving the helper for the intended
input range. Issue #5447 reports no successful proof of the full `i128` division harness.

## Recursive functions

`gcd` is recursive, and Kani verifies its contract by induction.
Kani runs the body of `gcd` once, and the recursive call uses the contract instead of the body:
Kani asserts the precondition of the call and assumes its postcondition.
This proves the contract for all the inputs that the harness covers, without unwinding the recursion.
Kani detects the recursion itself, including recursion through other functions (mutual recursion), closures, function pointers and trait objects.
A call to another instance of a generic function, such as `f::<u16>` from `f::<u8>`, is not a recursive call:
Kani asserts its contract around its body, as for a call to any other function with a contract, and checks its writes against the `modifies` clause of `f::<u8>`.
A harness checks the contract of only one instance of a generic function (see [Generic functions](#generic-functions)).

Keep in mind that:

- The contract must be strong enough to be proved by induction, because Kani only knows what the postcondition states about the result of the recursive call.
  A contract that holds can still fail.
  For example, a function `count(n)` that returns `count(n - 1) + 1` and `0` for `n == 0` satisfies `#[kani::ensures(|r| *r <= 10)]` for `n <= 10`, but from `count(n - 1) <= 10` Kani can only deduce `count(n) <= 11`.
  Strengthen such a contract: `#[kani::ensures(|r| *r == n)]` can be proved by induction.
  Kani always checks the contract of a recursive function by induction: there is no option to unwind the recursion instead.
- Kani proves partial correctness: the contract holds whenever the function returns.
  Kani does not check that the recursion terminates, so the contract of a function that calls itself forever is verified.
- The harness must cover every input that the recursive calls can reach.
  Kani assumes the contract for every recursive call, whatever its arguments, but it checks the body only for the inputs that the harness gives.
  If the harness restricts its inputs, a false contract can verify.
  For example, if `f(false)` calls `f(true)`, a harness that only calls `f(false)` never checks the body of `f(true)`, and it uses the contract for the result of `f(true)`.
  Use `kani::any()` for the arguments, and for the statics and the memory that the function reads, and state the restrictions in the precondition.
- Only the first call runs the body of the function.
  The recursive calls are replaced by the contract, so a panic or a `kani::cover!` that only a recursive call reaches is not reached.
  For such a call, only what the contract says about panics applies (see `panics_if` and `panics_only_if` above).
  For example, a `#[kani::should_panic]` harness fails if the function only panics in a recursive call and its contract does not allow that panic.
- The converse also holds: a satisfied `kani::cover!` or a panic that a `#[kani::should_panic]` harness observes may come from the replacement of a recursive call, not from a real execution.
  The replacement returns any value that the contract allows, including values that the function never returns.
  So under induction, such a result shows what the contract allows, not what the function does.
- The contract replacement generates the return value and the `modifies` targets with `kani::any()`, so their types must implement `kani::Arbitrary` when the function is recursive.
  Otherwise, Kani reports a compile-time error at the contract.
  Contracts of functions that are not recursive do not need it.
- The `kani::Arbitrary` implementations that the replacement uses must produce every value that the function can produce.
  Kani trusts them: an implementation that produces fewer values hides the results that it leaves out, and a false contract can verify.
  This also applies to verified stubs (`stub_verified`).
  The implementations that Kani provides, and the derived ones, produce every value of the type.

Kani detects the recursion at compile time, from the calls, function pointers and trait objects in the code that the function reaches.
If the function re-enters itself in another way, for example through a function pointer that the harness passes to it, Kani cannot check the contract by induction.
Verification then fails with a check that says that Kani could not detect this recursion at compile time, which is not currently supported by Kani.
This also holds for a re-entry while Kani evaluates a contract clause, such as the postcondition of a function that the body calls.

A call to the function made while Kani evaluates a contract clause runs the body of the function: it does not check the contract.
A `proof_for_contract` harness that never checks the contract, for example because it only calls the function in the contract clause of another function, fails as vacuous.
So does a harness whose inputs never satisfy the precondition of the function, for example a harness that calls `f(0)` when `f` requires `x > 0`.
As a consequence, a contract whose precondition no input satisfies on purpose, such as `#[kani::requires(false)]` on a function that callers must never call, cannot have a passing `proof_for_contract` harness.
Neither can a `#[kani::should_panic]` harness whose precondition panics on every input.
`stub_verified` still accepts such a contract, since it only needs a harness for it, but that harness fails.

The `#[kani::recursion]` attribute is deprecated.
Kani used to require it on recursive functions with a contract, but it now detects recursion, so the attribute has no effect, and Kani warns when it is used.

## Generic functions

A harness can check the contract of only one instance of a generic function, such as `f::<u8>` or `f::<u16>`: Kani enforces the `modifies` clause of one instance per harness.
Kani picks that instance when it compiles the harness, on the call graph of the harness, before it knows which instance the harness checks.
It enforces the nearest instance on that graph, the first by name if there is a tie.
It warns if the whole call graph reaches more than one instance.
The call graph counts every call and every reference to a function, such as a function pointer or a trait object, also in code that does not run: a branch that the assumptions of the harness rule out, an entry of a table of function pointers that the harness never calls, or a call in a contract clause.
For the pick, Kani leaves out most of the code of the functions that the harness replaces with `stub_verified`: their original body never runs, and a call in their contract clauses cannot start a check.
This rule is approximate.
In the code of such a function, which includes every closure, function and type defined inside it, Kani counts the calls to Kani functions, such as the `kani::any` that generates its return value and its `modifies` targets, and to drop glue, wherever they are, also in its clauses and in its original body.
It leaves out its other calls, and what they call in turn.
It counts the function pointers and trait objects that this code creates, but the same rule applies to the calls of a function defined inside the verified stub, even when the harness calls it later through a pointer.
So a `kani::any` or a drop in the original body counts, although it never runs, and a closure written in a clause, which the harness calls later through a function pointer, does not count, although it runs.
Either can make Kani pick another instance than the one that the harness checks, so that the harness fails, but neither can make a harness pass ([#5350](https://github.com/model-checking/kani/issues/5350)).
The call graph can also miss a call, for example through a function pointer or a trait object that the first call returned, or through an `extern` declaration of a Rust function.
So Kani checks at run time that a harness checks the contract of one call, to the instance whose `modifies` clause it enforces.
A call outside a contract clause that would start a second check fails verification, whatever its instance, and so does a first check of another instance.
This includes a call from the `Drop` implementation of an argument that the function takes by value but does not consume.
The check ends before the function drops such an argument, so Kani reports the call as a second check, although in the program it is a recursive call.
A call made while Kani evaluates a contract clause does not start a check.
This run-time check never lets a harness pass, but if Kani picked another instance than the one that the harness checks, the harness fails, even if that instance respects its frame ([#5350](https://github.com/model-checking/kani/issues/5350)).
For example, a harness that calls `f::<u16>`, and also `f::<u8>` on a branch that its assumptions rule out, fails if Kani picks `f::<u8>`.
So check each instance in a harness that does not mention any other instance of the function, even in code that does not run.
