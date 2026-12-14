# Overrides

As explained in [Comparison with other
tools](./tool-comparison.md#comparison-with-other-tools), Kani is based on a
technique called model checking, which verifies a program without actually
executing it. It does so through encoding the program and analyzing the encoded
version. The encoding process often requires "modeling" some of the library
functions to make them suitable for analysis. Typical examples of functionality
that requires modeling are system calls and I/O operations. In some cases, Kani
performs such encoding through overriding some of the definitions in the Rust
standard library.

The following table lists some of the symbols that Kani
overrides and a description of their behavior compared to the `std` versions:

Name | Description |
---  | --- |
`assert`, `assert_eq`, and `assert_ne` macros | Skips string formatting code, generates a more informative message and performs some instrumentation |
`debug_assert`, `debug_assert_eq`, and `debug_assert_ne` macros | Rewrites as equivalent `assert*` macro |
`print`, `eprint`, `println`, and `eprintln` macros | Skips string formatting and I/O operations (see [Formatting in the print macros](#formatting-in-the-print-macros)) |
`unreachable` macro | Skips string formatting and invokes `panic!()` |
`std::process::{abort, exit}` functions | Invokes `panic!()` to abort the execution |

## Formatting in the print macros

By default, `print!`, `eprint!`, `println!` and `eprintln!` evaluate their arguments but do not
format them, so the `Display` and `Debug` implementations of the arguments never run, and Kani
does not check them. Undefined behavior inside them, such as a read through a dangling reference
that only the formatting code makes, is not reported.

With the unstable option `-Z print-formatting`, the print macros run the formatting code and write
the output into a sink that discards it, so the `Display` and `Debug` implementations are checked
like any other code. As in `std`, the macros panic if an implementation returns an error. The sink
reads the first and the last byte of every string it receives, as a real stream would read them all.
Formatting adds code to verify, so it can make a harness slower, in particular with symbolic
values.

