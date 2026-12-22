// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Implementation of the function contracts code generation.
//!
//! The most exciting part is the handling of `requires`, `panics_if`,  and `ensures`, the main
//! entry point to which is [`pre_post_main`]. Most of the code
//! generation for that is implemented on [`ContractConditionsHandler`] with
//! [`ContractFunctionState`] steering the code generation. The function state
//! implements a state machine in order to be able to handle multiple attributes
//! on the same function correctly.
//!
//! ## How the handling for `requires`, `panics_if`, `modifies`, and `ensures` works.
//!
//! Our aim is to generate a "check" function that can be used to verify the
//! validity of the contract and a "replace" function that can be used as a
//! stub, generated from the contract that can be used instead of the original
//! function.
//!
//! Let me first introduce the constraints which we are operating under to
//! explain why we need the somewhat involved state machine to achieve this.
//!
//! Proc-macros are expanded one-at-a-time, outside-in and they can also be
//! renamed. Meaning the user can do `use kani::requires as precondition` and
//! then use `precondition` everywhere.  We want to support this functionality
//! instead of throwing a hard error but this means we cannot detect if a given
//! function has further contract attributes placed on it during any given
//! expansion. As a result every expansion needs to leave the code in a valid
//! state that could be used for all contract functionality, but it must allow
//! further contract attributes to compose with what was already generated. In
//! addition, we also want to make sure to support non-contract attributes on
//! functions with contracts.
//!
//! To this end we generate attributes in a two-phase approach: initial and subsequent expansions.
//!
//! The initial expansion modifies the original function to contains all necessary instrumentation
//! contracts need to be analyzed. It will do the following:
//! 1. Annotate the function with extra `kanitool` attributes
//! 2. Generate closures for each contract processing scenario (recursive check, simple check,
//!    replacement, and regular execution).
//!
//! Subsequent expansions will detect the existence of the extra `kanitool` attributes,
//! and they will only expand the body of the closures generated in the initial phase.
//!
//! Note: We place marker attributes at the bottom of the attribute stack (innermost),
//! otherwise they would not be visible to the future macro expansions.
//!
//! ## Check closure
//!
//! Generates a `__kani_<fn_name>_check` closure that assumes preconditions
//! and asserts postconditions. The check closure is also marked as generated
//! with the `#[kanitool::is_contract_generated(check)]` attribute.
//!
//! Decorates the original function with `#[kanitool::checked_by =
//! "__kani_check_<fn_name>"]`.
//!
//! The check function is a copy of the original function with preconditions
//! added before the body and postconditions after as well as injected before
//! every `return` (see [`PostconditionInjector`]). All arguments are captured
//! by the closure.
//!
//! ## Replace Function
//!
//! As the mirror to that also generates a `__kani_replace_<fn_name>`
//! closure that asserts preconditions and assumes postconditions. The replace
//! function is also marked as generated with the
//! `#[kanitool::is_contract_generated(replace)]` attribute.
//!
//! Decorates the original function with `#[kanitool::replaced_by =
//! "__kani_replace_<fn_name>"]`.
//!
//! ## Inductive Verification
//!
//! To efficiently check recursive functions we verify them inductively. To
//! be able to do this we need both the check and replace closures we have seen
//! before.
//!
//! Inductive verification is comprised of a hypothesis and an induction step.
//! The hypothesis in this case is the replace closure. It represents the
//! assumption that the contract holds if the preconditions are satisfied. The
//! induction step is the check closure, which ensures that the contract holds,
//! assuming the preconditions hold.
//!
//! The macros cannot tell whether a function is recursive, so they only
//! generate the closures. The Kani compiler replaces the mode selection of the
//! function under contract verification with a call to
//! `kani::internal::contract_check_mode`, which picks the mode of each call at
//! run time: the first call runs the check closure (induction step), and a call
//! that re-enters the same instance while the check runs uses the replace
//! closure (application of the induction hypothesis) if the compiler found a
//! call path back to the instance. Otherwise the re-entry fails verification as
//! an unsupported construct (see `check_modes` in kani-compiler). Because the
//! replacement only checks the conditions and does not perform other
//! computation we will only ever go "one recursion level deep", making
//! inductive verification very efficient.
//!
//! ## Assert closure
//! By default, if we are not checking the function's contract or stubbing it,
//! (i.e., if we are not using the check or replace closures),
//! we use its assert closure, which asserts both preconditions and postconditions.
//! This behavior is useful for verifying that a function does not violate the contracts of its dependencies.
//! For example:
//! ```ignore
//!  #[kani::requires(x >= 0)]
//!  fn foo(x: i32) {
//!    bar(x);
//!  }
//!  
//!  #[kani::requires(x > 0)]
//!  fn bar(x: i32) { }
//! ```
//! If we call foo(0), we would satisfy foo's check closure, since we satisfy foo's precondition.
//! However, we would violate bar's precondition that x > 0.
//! By using bar's assert closure instead of its original body, we can assert that callers of bar respect its contract
//! and catch this issue.
//!
//! We register this closure as `#[kanitool::asserted_with = "__kani_assert_..."]`
//!
//! # Complete example
//!
//! ```
//! #[kani::requires(divisor != 0)]
//! #[kani::ensures(|result : &u32| *result <= dividend)]
//! fn div(dividend: u32, divisor: u32) -> u32 {
//!     dividend / divisor
//! }
//! ```
//!
//! Turns into
//! ```
//! #[kanitool::checked_with = "__kani_check_div"]
//! #[kanitool::replaced_with = "__kani_replace_div"]
//! #[kanitool::asserted_with = "__kani_assert_div"]
//! #[kanitool::modifies_wrapper = "__kani_modifies_div"]
//! fn div(dividend: u32, divisor: u32) -> u32 {
//!     #[inline(never)]
//!     #[kanitool::fn_marker = "kani_force_fn_once"]
//!     const fn kani_force_fn_once<T, F: FnOnce() -> T>(f: F) -> F {
//!         f
//!     }
//!     #[inline(never)]
//!     #[kanitool::fn_marker = "kani_force_fn_once_with_args"]
//!     const fn kani_force_fn_once_with_args<A, T, F: FnOnce(A) -> T>(f: F) -> F {
//!         f
//!     }
//!     #[inline(never)]
//!     #[kanitool::fn_marker = "kani_register_contract"]
//!     const fn kani_register_contract<T, F: FnOnce() -> T>(f: F) -> T {
//!         unreachable!()
//!     }
//!     #[inline]
//!     #[kanitool::fn_marker = "kani_contract_mode"]
//!     const fn kani_contract_mode() -> kani::internal::Mode {
//!         kani::internal::ORIGINAL
//!     }
//!     let kani_contract_mode = kani_contract_mode();
//!     match kani_contract_mode {
//!         kani::internal::REPLACE => {
//!             #[kanitool::is_contract_generated(replace)]
//!             #[allow(dead_code, unused_variables, unused_mut)]
//!             let mut __kani_replace_div = kani_force_fn_once(|| -> u32 {
//!                 kani::assert(divisor != 0, stringify!(divisor != 0));
//!                 let result_kani_internal: u32 = kani::any_modifies();
//!                 let dividend = dividend;
//!                 let divisor = divisor;
//!                 kani::assume(kani::internal::apply_closure(
//!                     |result: &u32| *result <= dividend,
//!                     &result_kani_internal,
//!                 ));
//!                 result_kani_internal
//!             });
//!             kani_register_contract(__kani_replace_div)
//!         }
//!         kani::internal::SIMPLE_CHECK => {
//!             #[kanitool::is_contract_generated(check)]
//!             #[allow(dead_code, unused_variables, unused_mut)]
//!             let mut __kani_check_div = kani_force_fn_once(|| -> u32 {
//!                 kani::assume(divisor != 0);
//!                 let _wrapper_arg = ();
//!                 #[kanitool::is_contract_generated(wrapper)]
//!                 #[allow(dead_code, unused_variables, unused_mut)]
//!                 let mut __kani_modifies_div =
//!                     kani_force_fn_once_with_args(|_wrapper_arg: _| -> u32 { dividend / divisor });
//!                 kani::internal::contract_precondition_holds();
//!                 let result_kani_internal: u32 = __kani_modifies_div(_wrapper_arg);
//!                 kani::assert(
//!                     kani::internal::apply_closure(
//!                         |result: &u32| *result <= dividend,
//!                         &result_kani_internal,
//!                     ),
//!                     stringify!(|result: &u32| *result <= dividend),
//!                 );
//!                 result_kani_internal
//!             });
//!             kani_register_contract(__kani_check_div)
//!         }
//!         kani::internal::ASSERT => {
//!             #[kanitool::is_contract_generated(assert)]
//!             #[allow(dead_code, unused_variables, unused_mut)]
//!             let mut __kani_assert_div = kani_force_fn_once(|| -> u32 {
//!                 kani::assert(divisor != 0, stringify!(divisor != 0));
//!                 let mut body_wrapper = kani_force_fn_once(|| -> u32 { dividend / divisor });
//!                 let result_kani_internal: u32 = body_wrapper();
//!                 kani::assert(
//!                     kani::internal::apply_closure(
//!                         |result: &u32| *result <= dividend,
//!                         &result_kani_internal,
//!                     ),
//!                     stringify!(|result: &u32| *result <= dividend),
//!                 );
//!                 result_kani_internal
//!             });
//!             kani_register_contract(__kani_assert_div)
//!         }
//!         _ => dividend / divisor,
//!     }
//! }
//! ```
//!
//! Additionally, there is functionality that allows the referencing of
//! history values within the ensures statement. This means we can
//! precompute a value before the function is called and have access to
//! this value in the later ensures statement. This is done via the
//! `old` monad which lets you access the old state within the present
//! state. Each occurrence of `old` is lifted, so is is necessary that
//! each lifted occurrence is closed with respect to the function arguments.
//! The results of these old computations are placed into
//! `remember_kani_internal_XXX` variables which are hashed. Consider the following example:
//!
//! ```
//! #[kani::ensures(|result| old(*ptr + 1) == *ptr)]
//! #[kani::ensures(|result| old(*ptr + 1) == *ptr)]
//! #[kani::requires(*ptr < 100)]
//! #[kani::modifies(ptr)]
//! fn modify(ptr: &mut u32) {
//!     *ptr += 1;
//! }
//!
//! #[kani::proof_for_contract(modify)]
//! fn main() {
//!     let mut i = kani::any();
//!     modify(&mut i);
//! }
//!
//! ```
//!
//! This expands to
//!
//! ```
//! #[kanitool::checked_with = "__kani_check_modify"]
//! #[kanitool::replaced_with = "__kani_replace_modify"]
//! #[kanitool::asserted_with = "__kani_assert_modify"]
//! #[kanitool::modifies_wrapper = "__kani_modifies_modify"]
//! fn modify(ptr: &mut u32) {
//!    #[inline(never)]
//!     #[kanitool::fn_marker = "kani_force_fn_once"]
//!     const fn kani_force_fn_once<T, F: FnOnce() -> T>(f: F) -> F {
//!         f
//!     }
//!     #[inline(never)]
//!     #[kanitool::fn_marker = "kani_force_fn_once_with_args"]
//!     const fn kani_force_fn_once_with_args<A, T, F: FnOnce(A) -> T>(f: F) -> F {
//!         f
//!     }
//!     #[inline(never)]
//!     #[kanitool::fn_marker = "kani_register_contract"]
//!     const fn kani_register_contract<T, F: FnOnce() -> T>(f: F) -> T {
//!         unreachable!()
//!     }
//!     #[inline]
//!     #[kanitool::fn_marker = "kani_contract_mode"]
//!     const fn kani_contract_mode() -> kani::internal::Mode {
//!         kani::internal::ORIGINAL
//!     }
//!     let kani_contract_mode = kani_contract_mode();
//!     match kani_contract_mode {
//!         kani::internal::REPLACE => {
//!             #[kanitool::is_contract_generated(replace)]
//!             #[allow(dead_code, unused_variables, unused_mut)]
//!             let mut __kani_replace_modify = kani_force_fn_once(|| {
//!                 kani::assert(*ptr < 100, stringify!(*ptr < 100));
//!                 let remember_kani_internal_2e780b148d45b5c8 = *ptr + 1;
//!                 let remember_kani_internal_2e780b148d45b5c8 = *ptr + 1;
//!                 let __kani_modifies_target_0 = unsafe {
//!                     kani::internal::Pointer::assignable(kani::internal::untracked_deref(&ptr))
//!                 };
//!                 let result_kani_internal: () = kani::any_modifies();
//!                 unsafe { kani::internal::write_any(__kani_modifies_target_0) };
//!                 let ptr = ptr;
//!                 kani::assume(kani::internal::apply_closure(
//!                     |result| (remember_kani_internal_2e780b148d45b5c8) == *ptr,
//!                     &result_kani_internal,
//!                 ));
//!                 kani::assume(kani::internal::apply_closure(
//!                     |result| (remember_kani_internal_2e780b148d45b5c8) == *ptr,
//!                     &result_kani_internal,
//!                 ));
//!                 result_kani_internal
//!             });
//!             kani_register_contract(__kani_replace_modify)
//!         }
//!         kani::internal::SIMPLE_CHECK => {
//!             #[kanitool::is_contract_generated(check)]
//!             #[allow(dead_code, unused_variables, unused_mut)]
//!             let mut __kani_check_modify = kani_force_fn_once(|| {
//!                 kani::assume(*ptr < 100);
//!                 let remember_kani_internal_2e780b148d45b5c8 = *ptr + 1;
//!                 let remember_kani_internal_2e780b148d45b5c8 = *ptr + 1;
//!                 let _wrapper_arg = (ptr as *const _,);
//!                 #[kanitool::is_contract_generated(wrapper)]
//!                 #[allow(dead_code, unused_variables, unused_mut)]
//!                 let mut __kani_modifies_modify = kani_force_fn_once_with_args(|_wrapper_arg: _| {
//!                     *ptr += 1;
//!                 });
//!                 kani::internal::contract_precondition_holds();
//!                 let result_kani_internal: () = __kani_modifies_modify(_wrapper_arg);
//!                 kani::assert(
//!                     kani::internal::apply_closure(
//!                         |result| (remember_kani_internal_2e780b148d45b5c8) == *ptr,
//!                         &result_kani_internal,
//!                     ),
//!                     stringify!(|result| old(*ptr + 1) == *ptr),
//!                 );
//!                 kani::assert(
//!                     kani::internal::apply_closure(
//!                         |result| (remember_kani_internal_2e780b148d45b5c8) == *ptr,
//!                         &result_kani_internal,
//!                     ),
//!                     stringify!(|result| old(*ptr + 1) == *ptr),
//!                 );
//!                 result_kani_internal
//!             });
//!             kani_register_contract(__kani_check_modify)
//!         }
//!         kani::internal::ASSERT => {
//!             #[kanitool::is_contract_generated(assert)]
//!             #[allow(dead_code, unused_variables, unused_mut)]
//!             let mut __kani_assert_modify = kani_force_fn_once(|| {
//!                 kani::assert(*ptr < 100, stringify!(*ptr < 100));
//!                 let remember_kani_internal_2e780b148d45b5c8 = *ptr + 1;
//!                 let remember_kani_internal_2e780b148d45b5c8 = *ptr + 1;
//!                 let mut body_wrapper = kani_force_fn_once(|| {
//!                     *ptr += 1;
//!                 });
//!                 let result_kani_internal: () = body_wrapper();
//!                 kani::assert(
//!                     kani::internal::apply_closure(
//!                         |result| (remember_kani_internal_2e780b148d45b5c8) == *ptr,
//!                         &result_kani_internal,
//!                     ),
//!                     stringify!(|result| old(*ptr + 1) == *ptr),
//!                 );
//!                 kani::assert(
//!                     kani::internal::apply_closure(
//!                         |result| (remember_kani_internal_2e780b148d45b5c8) == *ptr,
//!                         &result_kani_internal,
//!                     ),
//!                     stringify!(|result| old(*ptr + 1) == *ptr),
//!                 );
//!                 result_kani_internal
//!             });
//!             kani_register_contract(__kani_assert_modify)
//!         }
//!         _ => {
//!             *ptr += 1;
//!         }
//!     }
//! }
//! ```

use proc_macro::TokenStream;
use proc_macro2::{Ident, Span, TokenStream as TokenStream2};
use quote::quote;
use strum_macros::Display;
use syn::{
    Error, Expr, ExprClosure, ImplItemFn, ItemFn, TraitItemFn, parse_macro_input, parse_quote,
};

mod assert;
mod bootstrap;
mod check;
#[macro_use]
mod helpers;
mod initialize;
mod replace;
mod shared;

const INTERNAL_RESULT_IDENT: &str = "result_kani_internal";

pub fn requires(attr: TokenStream, item: TokenStream) -> TokenStream {
    contract_main(attr, item, ContractConditionsType::Requires)
}

pub fn panics_only_if(attr: TokenStream, item: TokenStream) -> TokenStream {
    contract_main(attr, item, ContractConditionsType::PanicsOnlyIf)
}

pub fn panics_if(attr: TokenStream, item: TokenStream) -> TokenStream {
    contract_main(attr, item, ContractConditionsType::PanicsIf)
}

pub fn ensures(attr: TokenStream, item: TokenStream) -> TokenStream {
    contract_main(attr, item, ContractConditionsType::Ensures)
}

pub fn modifies(attr: TokenStream, item: TokenStream) -> TokenStream {
    contract_main(attr, item, ContractConditionsType::Modifies)
}

/// This is very similar to the kani_attribute macro, but it instead creates
/// key-value style attributes which I find a little easier to parse.
macro_rules! passthrough {
    ($name:ident, $allow_dead_code:ident) => {
        pub fn $name(attr: TokenStream, item: TokenStream) -> TokenStream {
            let args = proc_macro2::TokenStream::from(attr);
            let fn_item = proc_macro2::TokenStream::from(item);
            let name = Ident::new(stringify!($name), proc_macro2::Span::call_site());
            let extra_attrs = if $allow_dead_code {
                quote!(#[allow(dead_code)])
            } else {
                quote!()
            };
            quote!(
                #extra_attrs
                #[kanitool::#name = stringify!(#args)]
                #fn_item
            )
            .into()
        }
    }
}

passthrough!(stub_verified, false);

pub fn proof_for_contract(attr: TokenStream, item: TokenStream) -> TokenStream {
    let args = proc_macro2::TokenStream::from(attr);
    let mut fn_item = parse_macro_input!(item as ItemFn);
    // Do not reset the contract state of `kani_core` here: a harness is also an
    // ordinary function, and a call to it while a contract check is in progress
    // must not change the state of that check. The state is zero-initialized
    // once, before the harness runs (see `CONTRACT_CLAUSE_DEPTH`).
    fn_item.block.stmts.insert(0, parse_quote!(kani::internal::init_contracts();));
    quote!(
        #[allow(dead_code)]
        #[kanitool::proof_for_contract = stringify!(#args)]
        #fn_item
    )
    .into()
}

/// Classifies the state a function is in the contract handling pipeline.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ContractFunctionState {
    /// This is the function already expanded with the closures.
    Expanded,
    /// This is the first time a contract attribute is evaluated on this
    /// function.
    Untouched,
}

/// The information needed to generate the bodies of check and replacement
/// functions that integrate the conditions from this contract attribute.
struct ContractConditionsHandler<'a> {
    /// Information specific to the type of contract attribute we're expanding.
    condition_type: ContractConditionsData,
    /// Body of the function this attribute was found on.
    annotated_fn: &'a ImplItemFn,
    /// An unparsed, unmodified copy of `attr`, used in the error messages.
    attr_copy: TokenStream2,
    /// The stream to which we should write the generated code.
    output: TokenStream2,
    /// The name of the check closure.
    check_name: String,
    /// The name of the replace closure.
    replace_name: String,
    /// The name of the assertion closure.
    assert_name: String,
    /// The name of the modifies closure.
    modify_name: String,
}

/// Which kind of contract attribute are we dealing with?
///
/// Pre-parsing version of [`ContractConditionsData`].
#[derive(Copy, Clone, Eq, PartialEq, Display)]
#[strum(serialize_all = "snake_case")]
enum ContractConditionsType {
    Requires,
    PanicsOnlyIf,
    PanicsIf,
    Ensures,
    Modifies,
}

/// Clause-specific information mostly generated by parsing the attribute.
///
/// [`ContractConditionsType`] is the corresponding pre-parse version.
enum ContractConditionsData {
    Requires {
        /// The contents of the attribute.
        attr: Expr,
    },
    /// `panics_only_if(attr)`: the function may panic only if `attr` holds on entry.
    PanicsOnlyIf {
        /// The contents of the attribute.
        attr: Expr,
    },
    /// `panics_if(attr)`: the function must panic if `attr` holds on entry.
    PanicsIf {
        /// The contents of the attribute.
        attr: Expr,
    },
    Ensures {
        /// The contents of the attribute.
        attr: ExprClosure,
    },
    Modifies {
        attr: Vec<Expr>,
    },
}

/// Enumeration that stores (some of) the contract mode values.
/// We elide the Original variant because we don't need it for any work in this crate.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum ContractMode {
    SimpleCheck,
    Replace,
    Assert,
}

impl<'a> ContractConditionsHandler<'a> {
    /// Handle the contract state and return the generated code
    fn dispatch_on(mut self, state: ContractFunctionState) -> TokenStream2 {
        match state {
            // We are on the already expanded function.
            ContractFunctionState::Expanded => self.handle_expanded(),
            ContractFunctionState::Untouched => self.handle_untouched(),
        }
        self.output
    }
}

/// The main meat of handling requires/panics_if/ensures contracts.
///
/// See the [module level documentation][self] for a description of how the code
/// generation works.
fn contract_main(
    attr: TokenStream,
    item: TokenStream,
    contract_typ: ContractConditionsType,
) -> TokenStream {
    // Contract expansion edits the body of the function,
    // so we can't allow applying contract attributes to method decls without bodies.
    if let Ok(trait_fn) = syn::parse::<TraitItemFn>(item.clone())
        && trait_fn.default.is_none()
    {
        let error_msg = format!(
            "#[kani::{contract_typ}] cannot be applied to trait function declarations without default bodies.\n\
             help: Apply this attribute to the implementation of the function instead.",
        );
        return Error::new(Span::call_site(), error_msg).into_compile_error().into();
    }
    let attr_copy = TokenStream2::from(attr.clone());
    let original_item = item.clone();
    let item_fn = parse_macro_input!(item as ImplItemFn);
    // A function may have at most one clause of each panic kind: several `panics_only_if`
    // clauses would have to be OR-ed, unlike several `requires` or `ensures` clauses.
    if matches!(
        contract_typ,
        ContractConditionsType::PanicsOnlyIf | ContractConditionsType::PanicsIf
    ) && item_fn.attrs.iter().any(|attr| {
        attr.path().segments.last().is_some_and(|segment| segment.ident == contract_typ.to_string())
    }) {
        let error_msg = format!("a function may have at most one `#[kani::{contract_typ}]` clause");
        return Error::new(Span::call_site(), error_msg).into_compile_error().into();
    }
    let function_state = ContractFunctionState::from_attributes(&item_fn.attrs);
    let handler = match ContractConditionsHandler::new(contract_typ, attr, &item_fn, attr_copy) {
        Ok(handler) => handler,
        Err(e) => return e.into_compile_error().into(),
    };
    // A clause that can leave the code that evaluates it (#5364).
    if let Some(early_exit) = handler.condition_type.early_exit_error(contract_typ) {
        early_exit.emit();
        return original_item;
    }

    handler.dispatch_on(function_state).into()
}
