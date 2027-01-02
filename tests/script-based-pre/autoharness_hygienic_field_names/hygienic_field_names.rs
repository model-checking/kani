// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The reproducer of https://github.com/model-checking/kani/issues/5429.

#![feature(decl_macro)]
enum Field {
    MacroCtxt,
}
macro x($macro_name : ident, $macro2_name : ident, $type_name : ident,
        $field_name : ident, $const_name : ident) {
    struct $type_name {
        field: Field,
        $field_name: Field,
    }
}
x!(test_fields, test_fields2, MyStruct, field, MY_CONST);
fn check_fields(s: MyStruct) {}
