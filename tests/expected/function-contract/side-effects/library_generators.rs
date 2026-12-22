// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Zfunction-contracts -Zmem-predicates

//! The value generators of the Kani library assume fixed conditions on the fresh values that they
//! create, some through `kani::any_where`: a clause may call them. `any_where` with a predicate of
//! user code stays checked (see `any_where_in_clause.rs`).

#[kani::requires({ let v: Vec<u8> = kani::bounded_any::<Vec<u8>, 2>(); v.len() <= 2 })]
fn bounded_vec(x: u8) -> u8 {
    x
}

#[kani::requires({ let b = <Box<[u8]> as kani::BoundedArbitrary>::bounded_any::<2>(); b.len() <= 2 })]
fn bounded_box_slice(x: u8) -> u8 {
    x
}

#[kani::requires({ let v = kani::vec::any_vec::<u8, 2>(); v.len() <= 2 })]
fn any_vec(x: u8) -> u8 {
    x
}

#[kani::requires({
    let generator = kani::PointerGenerator::<8>::new();
    let p = generator.any_in_bounds::<u8>().ptr;
    let q = generator.any_alloc_status::<u8>().ptr;
    !p.is_null() || q.is_null() || true
})]
fn pointer_generator(x: u8) -> u8 {
    x
}

#[kani::proof_for_contract(bounded_vec)]
#[kani::unwind(4)]
fn bounded_vec_check() {
    let _ = bounded_vec(kani::any());
}

#[kani::proof_for_contract(bounded_box_slice)]
#[kani::unwind(4)]
fn bounded_box_slice_check() {
    let _ = bounded_box_slice(kani::any());
}

#[kani::proof_for_contract(any_vec)]
#[kani::unwind(4)]
fn any_vec_check() {
    let _ = any_vec(kani::any());
}

#[kani::proof_for_contract(pointer_generator)]
#[kani::unwind(4)]
fn pointer_generator_check() {
    let _ = pointer_generator(kani::any());
}
