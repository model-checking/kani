// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Names for the fields and variants of an ADT that are unique within the ADT.
//!
//! A backend needs distinct names for the components of a struct, union or enum, but the Rust
//! names of fields (or variants) are not always distinct: macro hygiene tells apart two fields
//! that are both named `field`, as in `macro m($f:ident) { struct S { field: u8, $f: u8 } }`
//! with `m!(field)` (<https://github.com/model-checking/kani/issues/5429>). A name that more than
//! one field (or variant) of the same list has gets the index as a suffix after a `#`, which no
//! Rust identifier contains. Every other name is kept as is.
//!
//! Every place that names a field or variant, both when it declares a type and when it accesses
//! a component, must use these functions so that the names agree.

use rustc_abi::{FieldIdx, VariantIdx};
use rustc_middle::ty::{AdtDef, VariantDef};
use rustc_public::ty::{FieldDef as FieldDefStable, VariantDef as VariantDefStable};
use rustc_public_bridge::IndexedVal;
use std::fmt::Display;

/// The name at `idx` of `names`, with `#idx` appended if another entry has the same name.
fn unique_name<N: PartialEq + Display>(names: &[N], idx: usize) -> String {
    let name = &names[idx];
    if names.iter().filter(|other| *other == name).count() > 1 {
        format!("{name}#{idx}")
    } else {
        name.to_string()
    }
}

/// The name of field `idx` of `variant`.
pub fn field_name(variant: &VariantDef, idx: FieldIdx) -> String {
    let names: Vec<_> = variant.fields.iter().map(|field| field.name).collect();
    unique_name(&names, idx.as_usize())
}

/// The name of field `idx` of `fields`, the fields of a variant.
pub fn field_name_stable(fields: &[FieldDefStable], idx: usize) -> String {
    let names: Vec<_> = fields.iter().map(|field| field.name.as_str()).collect();
    unique_name(&names, idx)
}

/// The name of variant `idx` of `def`.
pub fn variant_name(def: AdtDef, idx: VariantIdx) -> String {
    let names: Vec<_> = def.variants().iter().map(|variant| variant.name).collect();
    unique_name(&names, idx.as_usize())
}

/// The name of `variant` among the variants of its enum.
pub fn variant_name_stable(variant: VariantDefStable) -> String {
    let names: Vec<_> = variant.adt_def().variants_iter().map(|variant| variant.name()).collect();
    unique_name(&names, variant.idx().to_index())
}
