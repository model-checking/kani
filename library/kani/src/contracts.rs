// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Kani implementation of function contracts.
//!
//! Function contracts are still under development. Using the APIs therefore
//! requires the unstable `-Zfunction-contracts` flag to be passed. You can join
//! the discussion on contract design by reading our
//! [RFC](https://model-checking.github.io/kani/rfc/rfcs/0009-function-contracts.html)
//! and [commenting on the tracking
//! issue](https://github.com/model-checking/kani/issues/2652).
//!
//! The function contract API is expressed as proc-macro attributes, and there
//! are two parts to it.
//!
//! 1. [Contract specification attributes](#specification-attributes-overview):
//!    [`requires`][macro@requires] and [`ensures`][macro@ensures].
//! 2. [Contract use attributes](#contract-use-attributes-overview):
//!    [`proof_for_contract`][macro@proof_for_contract] and
//!    [`stub_verified`][macro@stub_verified].
//!
//! ## Step-by-step Guide
//!
//! Let us explore using a workflow involving contracts on the example of a
//! simple division function `my_div`:
//!
//! ```
//! fn my_div(dividend: usize, divisor: usize) -> usize {
//!   dividend / divisor
//! }
//! ```
//!
//! With the contract specification attributes we can specify the behavior of
//! this function declaratively. The [`requires`][macro@requires] attribute
//! allows us to declare constraints on what constitutes valid inputs to our
//! function. In this case we would want to disallow a divisor that is `0`.
//!
//! ```
//! # use kani::requires;
//! #[requires(divisor != 0)]
//! # fn my_div(dividend: usize, divisor: usize) -> usize {
//! #  dividend / divisor
//! # }
//! ```
//!
//! This is called a precondition, because it is enforced before (pre-) the
//! function call. As you can see attribute has access to the functions
//! arguments. The condition itself is just regular Rust code. You can use any
//! Rust code, including calling functions and methods. However you may not
//! perform I/O (like [`println!`]) or mutate memory (like [`Vec::push`]).
//!
//! The [`ensures`][macro@ensures] attribute on the other hand lets us describe
//! the output value in terms of the inputs. You may be as (im)precise as you
//! like in the [`ensures`][macro@ensures] clause, depending on your needs. One
//! approximation of the result of division for instance could be this:
//!
//! ```
//! # use kani::ensures;
//! #[ensures(|result : &usize| *result <= dividend)]
//! # fn my_div(dividend: usize, divisor: usize) -> usize {
//! #  dividend / divisor
//! # }
//! ```
//!
//! This is called a postcondition and it also has access to the arguments and
//! is expressed in regular Rust code. The same restrictions apply as did for
//! [`requires`][macro@requires]. In addition to the postcondition is expressed
//! as a closure where the value returned from the function is passed to this
//! closure by reference.
//!
//! You may combine as many [`requires`][macro@requires] and
//! [`ensures`][macro@ensures] attributes on a single function as you please.
//! They all get enforced (as if their conditions were `&&`ed together) and the
//! order does not matter. In our example putting them together looks like this:
//!
//! ```
//! use kani::{requires, ensures};
//!
//! #[requires(divisor != 0)]
//! #[ensures(|result : &usize| *result <= dividend)]
//! fn my_div(dividend: usize, divisor: usize) -> usize {
//!   dividend / divisor
//! }
//! ```
//!
//! Once we are finished specifying our contract we can ask Kani to check it's
//! validity. For this we need to provide a proof harness that exercises the
//! function. The harness is created like any other, e.g. as a test-like
//! function with inputs and using `kani::any` to create arbitrary values.
//! However we do not need to add any assertions or assumptions about the
//! inputs, Kani will use the pre- and postconditions we have specified for that
//! and we use the [`proof_for_contract`][macro@proof_for_contract] attribute
//! instead of [`proof`](crate::proof) and provide it with the path to the
//! function we want to check.
//!
//! ```
//! # use kani::{requires, ensures};
//! #
//! # #[requires(divisor != 0)]
//! # #[ensures(|result : &usize| *result <= dividend)]
//! # fn my_div(dividend: usize, divisor: usize) -> usize {
//! #   dividend / divisor
//! # }
//! #
//! #[kani::proof_for_contract(my_div)]
//! fn my_div_harness() {
//!     my_div(kani::any(), kani::any());
//! }
//! ```
//!
//! The harness is checked like any other by running `cargo kani` and can be
//! specifically selected with `--harness my_div_harness`.
//!
//! Once we have verified that our contract holds, we can use perhaps it's
//! coolest feature: verified stubbing. This allows us to use the conditions of
//! the contract *instead* of it's implementation. This can be very powerful for
//! expensive implementations (involving loops for instance).
//!
//! Verified stubbing is available to any harness via the
//! [`stub_verified`][macro@stub_verified] harness attribute. We must provide
//! the attribute with the path to the function to stub, but unlike with
//! [`stub`](crate::stub) we do not need to provide a function to replace with,
//! the contract will be used automatically.
//!
//! ```
//! # use kani::{requires, ensures};
//! #
//! # #[requires(divisor != 0)]
//! # #[ensures(|result : &usize| *result <= dividend)]
//! # fn my_div(dividend: usize, divisor: usize) -> usize {
//! #   dividend / divisor
//! # }
//! #
//! #[kani::proof]
//! #[kani::stub_verified(my_div)]
//! fn use_div() {
//!   let v = kani::vec::any_vec::<char, 5>();
//!   let some_idx = my_div(v.len() - 1, 3);
//!   v[some_idx];
//! }
//! ```
//!
//! In this example the contract is sufficient to prove that the element access
//! in the last line cannot be out-of-bounds.
//!
//! ## Specification Attributes Overview
//!
//! The basic two specification attributes available for describing
//! function behavior are [`requires`][macro@requires] for preconditions and
//! [`ensures`][macro@ensures] for postconditions. Both admit arbitrary Rust
//! expressions as their bodies which may also reference the function arguments
//! but must not mutate memory or perform I/O. The postcondition may
//! additionally reference the return value of the function as the variable
//! `result`.
//!
//! In addition Kani provides the [`modifies`](macro@modifies) attribute. This
//! works a bit different in that it does not contain conditions but a comma
//! separated sequence of expressions that evaluate to pointers. This attribute
//! constrains to which memory locations the function is allowed to write. Each
//! expression can contain arbitrary Rust syntax, though it may not perform side
//! effects and it is also currently unsound if the expression can panic. For more
//! information see the [write sets](#write-sets) section.
//!
//! During verified stubbing the return value of a function with a contract is
//! replaced by a call to `kani::any`. As such the return value must implement
//! the `kani::Arbitrary` trait.
//!
//! In Kani, function contracts are optional. As such a function with at least
//! one specification attribute is considered to "have a contract" and any
//! absent specification type defaults to its most general interpretation
//! (`true`). All functions with not a single specification attribute are
//! considered "not to have a contract" and are ineligible for use as the target
//! of a [`proof_for_contract`][macro@proof_for_contract] of
//! [`stub_verified`][macro@stub_verified] attribute.
//!
//! ## Contract Use Attributes Overview
//!
//! Contract are used both to verify function behavior and to leverage the
//! verification result as a sound abstraction.
//!
//! Verifying function behavior currently requires the designation of at least
//! one checking harness with the
//! [`proof_for_contract`](macro@proof_for_contract) attribute. A harness may
//! only have one `proof_for_contract` attribute and it may not also have a
//! `proof` attribute.
//!
//! The checking harness is expected to set up the arguments that `foo` should
//! be called with and initialized any `static mut` globals that are reachable.
//! All of these should be initialized to as general value as possible, usually
//! achieved using `kani::any`. The harness must call e.g. `foo` at least once,
//! or Kani reports a compile error. If `foo` has type parameters, a harness
//! checks only one instantiation of those parameters, whose `modifies` clause
//! Kani enforces. Kani picks it on the call graph of the harness: the nearest
//! one (the first by name if there is a tie), and warns if there is more than
//! one. The call graph counts every call or reference, also in code that does
//! not run, but not most of the code of the functions that the harness
//! replaces with `stub_verified` (an approximation, which can cause false
//! failures but no false passes).
//! If the harness checks another instance than the one that Kani picked,
//! verification fails, even if that instance respects its frame (see
//! <https://github.com/model-checking/kani/issues/5350>), so check each
//! instance in a harness that does not mention the others.
//! A call from the checked instance to another instance is allowed: Kani
//! asserts the contract of that instance and checks its writes against the
//! `modifies` clause of the checked instance. The harness checks the contract
//! of one call, to the enforced instance. A call outside a contract clause that
//! would start a second check fails verification, whatever its instance, for
//! example a call through a function pointer that the first call returned. So
//! does a first check of another instance, for example one that the call graph
//! missed, such as a call through an `extern` declaration of a Rust function.
//!
//! If any inputs have special invariants you *can* use `kani::assume` to
//! enforce them but this may introduce unsoundness. In general all restrictions
//! on input parameters should be part of the [`requires`](macro@requires)
//! clause of the function contract.
//!
//! Once the contract has been verified it may be used as a verified stub. For
//! this the [`stub_verified`](macro@stub_verified) attribute is used.
//! `stub_verified` is a harness attribute, like
//! [`unwind`](macro@crate::unwind), meaning it is used on functions that are
//! annotated with [`proof`](macro@crate::proof). It may also be used on a
//! `proof_for_contract` proof.
//!
//! Unlike `proof_for_contract` multiple `stub_verified` attributes are allowed
//! on the same proof harness though they must target different functions.
//!
//! When Kani replaces a function by its contract, it does not drop the by-value
//! arguments that the body consumes (moves): the contract describes what
//! happens to them. It still drops the other by-value arguments when the
//! replacement returns, as the function does. The memory that a consumed
//! argument owns is not freed by the replacement, so CBMC's memory-leak check,
//! which Kani does not enable, may report it.
//!
//! ## Panic Conditions
//!
//! By default, a [`proof_for_contract`][macro@proof_for_contract] harness reports
//! every panic of the function under verification as a failure. Two clauses
//! describe functions that are meant to panic for some inputs:
//!
//! - [`panics_only_if(cond)`][macro@panics_only_if]: the function may panic only
//!   if `cond` held on entry. A panic when `cond` did not hold is a failure.
//! - [`panics_if(cond)`][macro@panics_if]: the function must panic if `cond` held
//!   on entry, i.e., returning is a failure. Without a `panics_only_if` clause, it
//!   may also panic only if `cond` held.
//!
//! Both conditions are evaluated on entry, after the preconditions. Undefined
//! behavior is still checked on every path, including paths that panic, and
//! postconditions are checked whenever the function returns. For example:
//!
//! ```
//! # use kani::{ensures, panics_if};
//! // Panics if and only if `divisor == 0`.
//! #[panics_if(divisor == 0)]
//! #[ensures(|result : &usize| *result <= dividend)]
//! fn my_div(dividend: usize, divisor: usize) -> usize {
//!     dividend / divisor
//! }
//! ```
//!
//! When the function is replaced by its contract with
//! [`stub_verified`][macro@stub_verified], the replacement may panic when the
//! `panics_only_if` condition holds, and panics when the `panics_if` condition
//! holds. The panic is a panic of the caller, so the caller has to avoid those
//! inputs or permit the panic in its own contract.
//!
//! A panic that these clauses permit is not a failed check, so it does not
//! satisfy `#[kani::should_panic]`. Under `--prove-safety-only`,
//! panics are assumed not to occur, so the clauses add no checks.
//!
//! A panic while a contract clause is evaluated, such as a division by zero in a
//! postcondition, is a panic of the contract and is never permitted.
//!
//! Known limitation: the destructors of by-value arguments that the function
//! body does not move out run after Kani has checked the function's return.
//! A panic in such a destructor is therefore reported as not permitted, and
//! `panics_if` reports a return, even though the panic happens inside the
//! function. This can only cause spurious failures, never hide a panic.
//!
//! ## Inductive Verification
//!
//! Function contracts use inductive verification to efficiently verify
//! recursive functions. In inductive verification a recursive function is
//! executed once and every recursive call instead uses the contract
//! replacement. In this way many recursive calls can be checked with a single
//! verification pass.
//!
//! Kani detects the recursion when it checks a contract: a call path from the
//! function back to itself, through direct calls, closures, function pointers
//! or trait objects. A call to another instance of a generic function is not a
//! recursive call. A recursion that Kani does not detect at compile time (for
//! example through a function pointer created by the harness) is not
//! supported: verification fails when the function re-enters itself. The
//! `#[kani::recursion]` attribute that Kani used to require on recursive
//! functions is deprecated and has no effect.
//!
//! Inductive verification proves partial correctness: the contract holds when
//! the function returns, but the termination of the recursion is not checked.
//! The contract must also be strong enough to be proved by induction. Since the
//! recursive calls are replaced by the contract, a panic or a `kani::cover!`
//! that only a recursive call reaches is not reached: only what the contract
//! says about panics applies to that call. Conversely, a satisfied
//! `kani::cover!` or a panic that a `#[kani::should_panic]` harness observes
//! may come from the replacement of a recursive call, not from a real
//! execution: the replacement returns any value that the contract allows,
//! including values that the function never returns.
//!
//! The harness must cover every input that the recursive calls can reach. Kani
//! assumes the contract for every recursive call, but it checks the body only
//! for the inputs that the harness gives, so a harness that restricts its
//! inputs can make a false contract verify. State the restrictions in the
//! [`requires`](macro@requires) clause instead.
//!
//! The replacement needs the return value and the `modifies` targets of a
//! recursive function to implement `kani::Arbitrary`, otherwise Kani reports a
//! compile-time error. Contracts of functions that are not recursive do not
//! need it to be checked. Kani trusts these implementations: they must produce
//! every value that the function can produce, otherwise a false contract can
//! verify. The same holds for verified stubs.
//!
//! ## Write Sets
//!
//! The [`modifies`](macro@modifies) attribute is used to describe which
//! locations in memory a function may assign to. The attribute contains a comma
//! separated series of expressions that reference the function arguments.
//! Syntactically any expression is permissible, though it may not perform side
//! effects (I/O, mutation) or panic. As an example consider this super simple
//! function:
//!
//! ```
//! #[kani::modifies(ptr, my_box.as_ref())]
//! fn a_function(ptr: &mut u32, my_box: &mut Box<u32>) {
//!     *ptr = 80;
//!     *my_box.as_mut() = 90;
//! }
//! ```
//!
//! Because the function performs an observable side-effect (setting both the
//! value behind the pointer and the value pointed-to by the box) we need to
//! provide a `modifies` attribute. Otherwise Kani will reject a contract on
//! this function.
//!
//! An expression used in a `modifies` clause must return a pointer to the
//! location that you would like to allow to be modified. This can be any basic
//! Rust pointer type (`&T`, `&mut T`, `*const T` or `*mut T`). In addition `T`
//! must implement [`Arbitrary`](super::Arbitrary). This is used to assign
//! `kani::any()` to the location when the function is used in a `stub_verified`.
//!
//! ## History Expressions
//!
//! Additionally, an ensures clause is allowed to refer to the state of the function arguments before function execution and perform simple computations on them
//! via an `old` monad. Any instance of `old(computation)` will evaluate the
//! computation before the function is called. It is required that this computation
//! is effect free and closed with respect to the function arguments.
//!
//! For example, the following code passes kani tests:
//!
//! ```
//! #[kani::modifies(a)]
//! #[kani::ensures(|result| old(*a).wrapping_add(1) == *a)]
//! #[kani::ensures(|result : &u32| old(*a).wrapping_add(1) == *result)]
//! fn add1(a : &mut u32) -> u32 {
//!     *a=a.wrapping_add(1);
//!     *a
//! }
//! ```
//!
//! Here, the value stored in `a` is precomputed and remembered after the function
//! is called, even though the contents of `a` changed during the function execution.
//!
pub use super::{
    ensures, modifies, panics_if, panics_only_if, proof_for_contract, requires, stub_verified,
};
