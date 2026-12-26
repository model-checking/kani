// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
//! Target information shared by the code generation backends.

use rustc_session::EarlySession;
use rustc_span::{Symbol, sym};
use rustc_target::spec::{Arch, Os};

/// The target features rustc requires every backend to report for the target.
/// Without them, rustc rejects some targets, e.g. on aarch64:
/// "target feature `neon` must be enabled to ensure that the ABI of the current
/// target can be implemented correctly".
pub fn required_target_features(sess: &EarlySession) -> Vec<Symbol> {
    // This code is adapted from the cranelift backend:
    // https://github.com/rust-lang/rust/blob/a124fb3cb7291d75872934f411d81fe298379ace/compiler/rustc_codegen_cranelift/src/lib.rs#L184
    if sess.target.arch == Arch::X86_64 && sess.target.os != Os::None {
        // x86_64 mandates SSE2 support and rustc requires the x87 feature to be enabled
        vec![sym::sse, sym::sse2, Symbol::intern("x87")]
    } else if sess.target.arch == Arch::AArch64 {
        match sess.target.os {
            Os::None => vec![],
            // On macOS the aes, sha2 and sha3 features are enabled by default and ring
            // fails to compile on macOS when they are not present.
            Os::MacOs => vec![sym::neon, sym::aes, sym::sha2, sym::sha3],
            // AArch64 mandates Neon support
            _ => vec![sym::neon],
        }
    } else if sess.target.arch == Arch::RiscV64 && sess.target.os != Os::None {
        // The features of `riscv64gc` (`+m,+a,+f,+d,+c,+zicsr,+zifencei,+relax`), with the features
        // each implies. The LP64D ABI requires `d`, and rustc warns when it is missing.
        ["a", "c", "d", "f", "m", "relax", "zaamo", "zalrsc", "zca", "zicsr", "zifencei", "zmmul"]
            .map(Symbol::intern)
            .to_vec()
    } else {
        vec![]
    }
}
