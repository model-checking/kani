// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! This module provides a mechanism which Kani can use to override standard codegen.
//! For example, we the Kani provides pseudo-functions, such as kani::assume().
//! These functions should not be codegenned as MIR.
//! Instead, we use a "hook" to generate the correct CBMC intrinsic.

mod hooks;

pub use hooks::{GotocHooks, fn_hooks};

pub(crate) use hooks::{
    CLAUSE_DEPTH_SYMBOL, QUANTIFIER_SAFETY_CHECK_ERROR, has_quantifier_safety_check,
    quantifier_callees,
};
