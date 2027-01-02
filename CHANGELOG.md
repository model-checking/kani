# Changelog

This file contains notable changes (e.g. breaking changes, major changes, etc.) in Kani releases.

This file was introduced starting Kani 0.23.0, so it only contains changes from version 0.23.0 onwards.

## [0.70.0]

### What's Changed
* Check nested clause evaluations and the values that loop contract expressions create by @feliperodri in https://github.com/model-checking/kani/pull/5400
* Release Kani on the 1st and 15th of each month, and document the releases by @feliperodri in https://github.com/model-checking/kani/pull/5399
* Autoharness: fix silent 16-element fallback for unbounded slice arguments by @PedroVIOliv in https://github.com/model-checking/kani/pull/5421
* Check the size limit of `Layout` in the allocation functions by @searchformyusername in https://github.com/model-checking/kani/pull/5422
* Fix compiler panic on thread locals of type `bool` by @akzarma in https://github.com/model-checking/kani/pull/5425
* Use one helper for the type of an rvalue in all passes by @akzarma in https://github.com/model-checking/kani/pull/5435
* Check that place projections through raw pointers stay in bounds by @jinyuanlu in https://github.com/model-checking/kani/pull/5438

### New Contributors
* @searchformyusername made their first contribution in https://github.com/model-checking/kani/pull/5422
* @akzarma made their first contribution in https://github.com/model-checking/kani/pull/5425

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.69.0...kani-0.70.0

## [0.69.0]

### Rust toolchain
Kani 0.69.0 uses `beta-2026-12-22`, the first Rust 1.102 beta, instead of a nightly toolchain. Kani follows the 1.102 betas until Rust 1.102.0 is released (2027-02-04), and then uses Rust stable releases.

### Known issues
The new check that contract clauses and loop contracts have no side effects (#5372) is not complete yet. It doesn't check a clause that runs inside another clause's evaluation, or the destructors of values that loop contract expressions create. A clause that calls a foreign `malloc` or `free` declared with integer types instead of pointers makes the compiler crash. A follow-up PR fixes these.

### What's Changed
* Add Arbitrary impl for char EscapeUnicode by @wodex1nhaoIeng in https://github.com/model-checking/kani/pull/4784
* Autoharness: configurable bounded-argument bounds, reported in the summary by @srivatsansamraj in https://github.com/model-checking/kani/pull/4793
* docs: fix issue reference for the --restrict-vtable soundness caveat by @tautschnig in https://github.com/model-checking/kani/pull/4810
* Autoharness: skip const-generic fns with const-block preconditions by @feliperodri in https://github.com/model-checking/kani/pull/4820
* Treat optional hooks as optional in the missing-function check by @srivatsansamraj in https://github.com/model-checking/kani/pull/4799
* Autoharness: support pattern types (RigidTy::Pat)  by @Tianshu-Huang in https://github.com/model-checking/kani/pull/4780
* Resolve multi-candidate methods on impls defined outside the type's module by @kasimte in https://github.com/model-checking/kani/pull/4778
* arbitrary.md: fix unclosed code block by @DanielEScherzer in https://github.com/model-checking/kani/pull/4845
* verification-results.md: fix broken link to check results section by @DanielEScherzer in https://github.com/model-checking/kani/pull/4844
* RFC: Structured verification results (export-json) by @ivmat in https://github.com/model-checking/kani/pull/4727
* Normalize type projections when computing pointer metadata by @feliperodri in https://github.com/model-checking/kani/pull/4815
* Walk the pattern type inside NonNull when codegenning a Box by @srivatsansamraj in https://github.com/model-checking/kani/pull/4801
* Autoharness: verify all formatting trait implementations by @srivatsansamraj in https://github.com/model-checking/kani/pull/4802
* Autoharness: support `&CStr` arguments under --bounded-arguments by @srivatsansamraj in https://github.com/model-checking/kani/pull/4804
* Fix byte/char index desync in last_two_items_of_path_match by @kasimte in https://github.com/model-checking/kani/pull/4828
* docs: fix concrete playback links in usage.md and verification-results.md by @NotAFlightRisk in https://github.com/model-checking/kani/pull/4878
* Autoharness: support `&ByteStr` arguments under --bounded-arguments by @srivatsansamraj in https://github.com/model-checking/kani/pull/4806
* Autoharness: support `&Formatter` and `&mut Formatter` arguments under --bounded-arguments by @srivatsansamraj in https://github.com/model-checking/kani/pull/4824
* Recover from an interrupted Kani bundle download by @feliperodri in https://github.com/model-checking/kani/pull/4873
* Fix stale signature assertion for the catch_unwind intrinsic by @feliperodri in https://github.com/model-checking/kani/pull/4819
* Fix assert! and cover! expansions in expression contexts by @trevordcampbell in https://github.com/model-checking/kani/pull/4875
* Add Arbitrary implementation for std::ascii::EscapeDefault by @acearyanarun in https://github.com/model-checking/kani/pull/4782
* LLBC: translate wrapping arithmetic as wrapping, and cover what the Charon bump will touch by @feliperodri in https://github.com/model-checking/kani/pull/4881
* Model SIMD pointer lanes as integers of the same width by @feliperodri in https://github.com/model-checking/kani/pull/4869
* LLBC: name inherent methods instead of aborting, and deduplicate the name builders by @feliperodri in https://github.com/model-checking/kani/pull/4882
* Move the Charon pin to current and drop the patch machinery by @feliperodri in https://github.com/model-checking/kani/pull/4883
* Instantiate path generic arguments during type resolution by @kasimte in https://github.com/model-checking/kani/pull/4865
* Re-enable the std_codegen test by @tautschnig in https://github.com/model-checking/kani/pull/4895
* Re-enable loop_assigns_for_vec with an invariant that establishes the length by @tautschnig in https://github.com/model-checking/kani/pull/4896
* Fix -Z uninit-checks compiler hang on cyclic points-to graphs by @tautschnig in https://github.com/model-checking/kani/pull/4898
* Fix -Z uninit-checks panic on zero-sized primitive layouts by @tautschnig in https://github.com/model-checking/kani/pull/4899
* Support -Z valid-value-checks for scalar niche-optimized enums by @tautschnig in https://github.com/model-checking/kani/pull/4900
* Fix compiler_builtins upstream monomorphizations errors by inlining kani_contract_mode by @zjp-CN in https://github.com/model-checking/kani/pull/4312
* Report the failure exit code under `--quiet` by @ivmat in https://github.com/model-checking/kani/pull/4771
* Autoharness: support `&Wtf8` arguments under --bounded-arguments by @srivatsansamraj in https://github.com/model-checking/kani/pull/4809
* Fetch a candidate's MIR with the provider that serves its body kind by @feliperodri in https://github.com/model-checking/kani/pull/4848
* Strip the crate prefix from scanner names to match kani list by @Tianshu-Huang in https://github.com/model-checking/kani/pull/4903
* Ignore empty and repeated whitespace in `RUSTFLAGS` by @feliperodri in https://github.com/model-checking/kani/pull/4835
* Fix ICE on pattern types over wide pointers under -Z valid-value-checks by @Tianshu-Huang in https://github.com/model-checking/kani/pull/4856
* Build and lint the LLBC backend with warnings denied in its CI job by @feliperodri in https://github.com/model-checking/kani/pull/4886
* Handle failed constant evaluation gracefully in reachability by @feliperodri in https://github.com/model-checking/kani/pull/4818
* Autoharness: generate `&Wtf8` values with unpaired surrogates by @srivatsansamraj in https://github.com/model-checking/kani/pull/4862
* Autoharness: do not derive `Arbitrary` through a `NonNull` field by @srivatsansamraj in https://github.com/model-checking/kani/pull/4864
* benchcomp: scale the solver-time threshold to whether the SAT instance changed by @feliperodri in https://github.com/model-checking/kani/pull/4846
* Report variadic functions with a non-C ABI as unsupported by @feliperodri in https://github.com/model-checking/kani/pull/4836
* Say why `kani_contract_mode` is `#[inline]` while the other contract markers are not by @feliperodri in https://github.com/model-checking/kani/pull/4912
* Add a weekly Charon update job, and run the LLBC regression in the toolchain job by @tautschnig in https://github.com/model-checking/kani/pull/4920
* Keep a rustc wrapper out of Kani's build by @feliperodri in https://github.com/model-checking/kani/pull/4872
* Raise the harness timeout of the cargo_autoharness_fmt_impls test by @tautschnig in https://github.com/model-checking/kani/pull/4923
* Stop after codegen with `-Z lean` instead of failing to link a goto model by @tautschnig in https://github.com/model-checking/kani/pull/4924
* Fail verification when CBMC exits abnormally after reporting results by @Talha-Dmr in https://github.com/model-checking/kani/pull/4910
* Remove the unreachable `deref_box` by @srivatsansamraj in https://github.com/model-checking/kani/pull/4861
* Make the LLBC regression require Kani to exit successfully by @tautschnig in https://github.com/model-checking/kani/pull/4925
* Report SIMD intrinsics on non-SIMD operands as unsupported by @srivatsansamraj in https://github.com/model-checking/kani/pull/4922
* Resolve fn-pointer type arguments in contract target paths by @kasimte in https://github.com/model-checking/kani/pull/4916
* Treat pointer and `Box` locals of function items as ordinary variables by @srivatsansamraj in https://github.com/model-checking/kani/pull/4892
* Fill omitted defaulted generic parameters during type resolution by @kasimte in https://github.com/model-checking/kani/pull/4915
* Use a null pointer for zero-sized slice targets of modifies clauses by @Talha-Dmr in https://github.com/model-checking/kani/pull/4932
* Only use CBMC results that are followed by CBMC's overall status by @Talha-Dmr in https://github.com/model-checking/kani/pull/4928
* Autoharness: try `()` when instantiating generic functions by @wodex1nhaoIeng in https://github.com/model-checking/kani/pull/4880
* Report a SIMD intrinsic monomorphized with a scalar instead of crashing by @feliperodri in https://github.com/model-checking/kani/pull/4927
* Fix coverage region parsing for filenames with spaces by @wodex1nhaoIeng in https://github.com/model-checking/kani/pull/4936
* Keep loop attributes and labels when rewriting `while let` and `for` loops with a loop invariant by @Talha-Dmr in https://github.com/model-checking/kani/pull/4930
* Only rewrite the jumps that leave a `prev` loop's body by @tautschnig in https://github.com/model-checking/kani/pull/4937
* Stop a SIMD comparison with float mask lanes from aborting the crate by @feliperodri in https://github.com/model-checking/kani/pull/4951
* Fix missing thread prefixes in parallel verification output by @wodex1nhaoIeng in https://github.com/model-checking/kani/pull/4944
* Fix codegen crashes on SVE tuples and non-power-of-two `Simd` on aarch64 by @feliperodri in https://github.com/model-checking/kani/pull/4964
* CI: install z3 from its release on macOS by @feliperodri in https://github.com/model-checking/kani/pull/5038
* Support `simd_reduce_max` and `simd_reduce_min` on integer lanes by @srivatsansamraj in https://github.com/model-checking/kani/pull/4934
* Migrate --export-json to the RFC 0015 document shape by @ivmat in https://github.com/model-checking/kani/pull/4941
* Fix compiletest help commands panicking after printing usage by @wodex1nhaoIeng in https://github.com/model-checking/kani/pull/4945
* Run each harness as its own rayon job so `-j N` workers do not idle at the end of a run by @jadenfix in https://github.com/model-checking/kani/pull/5031
* Check `#[kani::loop_decreases]` clauses whose measure is a variable by @Talha-Dmr in https://github.com/model-checking/kani/pull/4946
* Support the `abort_immediate` intrinsic by @kasimte in https://github.com/model-checking/kani/pull/5037
* Handle let-chain conditions in #[kani::loop_invariant] by @kasimte in https://github.com/model-checking/kani/pull/4948
* Fix seven compiler crashes found by @nuczyc by @feliperodri in https://github.com/model-checking/kani/pull/5006
* Keep a contract's harnesses in kani list when the harness is declared first by @Tianshu-Huang in https://github.com/model-checking/kani/pull/5106
* Restructure and update the autoharness reference page by @CYJ904 in https://github.com/model-checking/kani/pull/4991
* Keep earlier PointerGenerator pointers valid when generating more by @feliperodri in https://github.com/model-checking/kani/pull/5108
* Keep loop attributes on rewritten for loops and add loop-only locals to loop_modifies by @Talha-Dmr in https://github.com/model-checking/kani/pull/4947
* Move an owned receiver into the replace closure so const fns with contracts compile by @kasimte in https://github.com/model-checking/kani/pull/4985
* Make KaniIter for Range::len total so a symbolic range with start > end does not underflow by @kasimte in https://github.com/model-checking/kani/pull/4956
* Fix projections after a subslice at mir-opt-level 2 by @srivatsansamraj in https://github.com/model-checking/kani/pull/4973
* Fix compiler panics on structs and tuples with a slice tail by @sankalpsthakur in https://github.com/model-checking/kani/pull/5034
* Report invalid SIMD splat/extract/insert/shuffle instantiations as unsupported by @srivatsansamraj in https://github.com/model-checking/kani/pull/4972
* Report an invalid `bool` constant as undefined behavior by @srivatsansamraj in https://github.com/model-checking/kani/pull/4975
* Autoharness: fail a harness that no generated input reaches by @srivatsansamraj in https://github.com/model-checking/kani/pull/4978
* Evaluate `overflow_checks()` to the session's setting by @srivatsansamraj in https://github.com/model-checking/kani/pull/4980
* Report simd_reduce_max/min with a result type other than the lane type as unsupported by @srivatsansamraj in https://github.com/model-checking/kani/pull/5044
* Read constant pointer offsets and slice lengths from the pointer by @srivatsansamraj in https://github.com/model-checking/kani/pull/4976
* Report downcast into uninhabited enum variant as unsupported instead of crashing by @CYJ904 in https://github.com/model-checking/kani/pull/5119
* Rebase mined getter invariants onto the receiver's field path by @wodex1nhaoIeng in https://github.com/model-checking/kani/pull/5087
* Ignore `min_length` of a constant index into an array by @srivatsansamraj in https://github.com/model-checking/kani/pull/4974
* Do not panic in `kani-cov` on files without coverage results by @sankalpsthakur in https://github.com/model-checking/kani/pull/5139
* Don't ICE when rustc changes the return type of `catch_unwind` by @paulocsanz in https://github.com/model-checking/kani/pull/4996
* Write the RFC 0015 INCOMPLETE marker before --export-json verification by @ivmat in https://github.com/model-checking/kani/pull/5062
* Autoharness: support MultiCharEq searcher arguments under --bounded-arguments by @CYJ904 in https://github.com/model-checking/kani/pull/5064
* Resolve method-level generics in trait stubs and contracts by @v3risec in https://github.com/model-checking/kani/pull/5135
* Fix nested quantifier capture projection and guard unsupported safety checks by @v3risec in https://github.com/model-checking/kani/pull/5136
* Fix `--concrete-playback=inplace` inside a workspace member by @sankalpsthakur in https://github.com/model-checking/kani/pull/5142
* Pin Z3 in kani-dependencies and bump it automatically by @feliperodri in https://github.com/model-checking/kani/pull/5039
* Fix aliasing UB in the async executor and in a copy test by @feliperodri in https://github.com/model-checking/kani/pull/5058
* Report explicit tail calls as unsupported instead of panicking by @mvanhorn in https://github.com/model-checking/kani/pull/5152
* Switch the macos-14 CI jobs to macos-15 by @srivatsansamraj in https://github.com/model-checking/kani/pull/5138
* Preserve specialization `default` in function contract attributes by @Tiramisu-Cake in https://github.com/model-checking/kani/pull/5153
* Fix debug assertion in `determine_targets` for autoharness with `--harness` by @ivmat in https://github.com/model-checking/kani/pull/5063
* Replace deprecated serde_yaml with serde-saphyr in compiletest by @jadhavgaurav in https://github.com/model-checking/kani/pull/5012
* Fix ICE reading the discriminant of an enum whose niche starts above u64::MAX by @frederickjjoubert in https://github.com/model-checking/kani/pull/5066
* Parse CBMC `--show-properties` output by @r-near in https://github.com/model-checking/kani/pull/5092
* Fix loop contract attributes on loops in match arms by @v3risec in https://github.com/model-checking/kani/pull/5134
* Fix value-validity checks for initialization stores and field projections by @v3risec in https://github.com/model-checking/kani/pull/5057
* Avoid saturating method calls in contract clause depth helpers by @r-near in https://github.com/model-checking/kani/pull/5093
* Fix atomic store reads and initialization tracking by @v3risec in https://github.com/model-checking/kani/pull/5115
* Add end-to-end tests for the RFC 0015 export by @ivmat in https://github.com/model-checking/kani/pull/5154
* Autoharness: skip fns whose `const {}` blocks depend on a substituted type by @acearyanarun in https://github.com/model-checking/kani/pull/4981
* Respect explicit stubs when detecting contract-generation cycles by @Kieran-Hulsman in https://github.com/model-checking/kani/pull/5008
* Autoharness: report bounded Rc/Arc reference-count models by @acearyanarun in https://github.com/model-checking/kani/pull/5070
* Reuse the verify-std build when its inputs are unchanged by @srivatsansamraj in https://github.com/model-checking/kani/pull/5133
* Support ordinary stubs of functions with contracts by @Tiramisu-Cake in https://github.com/model-checking/kani/pull/5204
* Give the x87_f80_raw lang item its rustc size by @feliperodri in https://github.com/model-checking/kani/pull/5197
* Do not reuse a static's storage for an equal-bytes constant by @r-near in https://github.com/model-checking/kani/pull/5089
* Avoid dereferencing volatile loads of zero-sized types by @Tiramisu-Cake in https://github.com/model-checking/kani/pull/5159
* LLBC: translate MIR without rustc's optimizations, so Aeneas accepts generic code by @feliperodri in https://github.com/model-checking/kani/pull/5045
* Uninit checks: support pointers to trait objects by @feliperodri in https://github.com/model-checking/kani/pull/5192
* Scope autoharness default bounds to automatic harnesses by @acearyanarun in https://github.com/model-checking/kani/pull/5112
* Reset memory initialization state in automatic harnesses by @Tiramisu-Cake in https://github.com/model-checking/kani/pull/5183
* Report recursive calls in delayed UB analysis instead of overflowing the stack by @Tiramisu-Cake in https://github.com/model-checking/kani/pull/5184
* Keep delayed UB instrumentation specific to each harness by @Tiramisu-Cake in https://github.com/model-checking/kani/pull/5195
* Accept source-built CBMC versions in the schema-validation test by @feliperodri in https://github.com/model-checking/kani/pull/5198
* Reject ordinary stubs of contract targets by @Tiramisu-Cake in https://github.com/model-checking/kani/pull/5211
* Lower native assertion failures through the GOTO panic hook by @v3risec in https://github.com/model-checking/kani/pull/5203
* RFC: Panic conditions in function contracts by @tautschnig in https://github.com/model-checking/kani/pull/3893
* Add panics_only_if and panics_if contract clauses by @tautschnig in https://github.com/model-checking/kani/pull/4230
* Disable MIR inlining when stubbing is enabled by @r-near in https://github.com/model-checking/kani/pull/5095
* C-FFI: declare C functions returning void as void by @sliedes in https://github.com/model-checking/kani/pull/5171
* Preserve memory initialization checks at unresolved calls by @Tiramisu-Cake in https://github.com/model-checking/kani/pull/5172
* Read a local unit value in the volatile ZST test by @Tiramisu-Cake in https://github.com/model-checking/kani/pull/5210
* Fix arith_offset for zero-sized pointees by @v3risec in https://github.com/model-checking/kani/pull/5202
* Build kissat for macOS 11.0 and check the bundle's minimum macOS by @feliperodri in https://github.com/model-checking/kani/pull/5161
* Valid-value checks: check reads of untyped bytes, not untyped writes by @feliperodri in https://github.com/model-checking/kani/pull/5205
* Update pin-project-lite to 0.2.19 by @xiaoxiangmoe in https://github.com/model-checking/kani/pull/5256
* Fix -Z uninit-checks crash on cross-crate constructors used as functions by @acearyanarun in https://github.com/model-checking/kani/pull/5113
* Document the (refcount) marker in the remaining autoharness passages by @acearyanarun in https://github.com/model-checking/kani/pull/5245
* Add `--output <DIR>` to `list` and write `list --format` files to the target directory by @hiepnnguyentcu in https://github.com/model-checking/kani/pull/5227
* Support sub-array projections in codegen by @feliperodri in https://github.com/model-checking/kani/pull/5219
* Loop contracts: add nested loops' generated locals to an explicit loop_modifies by @feliperodri in https://github.com/model-checking/kani/pull/5209
* Do not require a function's symbol for its function item value by @feliperodri in https://github.com/model-checking/kani/pull/5220
* Uninit checks: support unions nested in other types and raw pointers to unions by @feliperodri in https://github.com/model-checking/kani/pull/5196
* Accept PointeeSized pointers in the memory predicates by @PedroVIOliv in https://github.com/model-checking/kani/pull/5275
* Uninit checks: taking the address of a place behind a raw pointer reads nothing by @tautschnig in https://github.com/model-checking/kani/pull/5283
* Check the size of the layout passed to `__rust_realloc` by @tautschnig in https://github.com/model-checking/kani/pull/5284
* Avoid CBMC aborts when copying padded unions with zero-sized fields by @Tiramisu-Cake in https://github.com/model-checking/kani/pull/5176
* Move Arbitrary impl for Duration from kani into kani_core by @bardiharborow in https://github.com/model-checking/kani/pull/5270
* Move `kani list --std` and `kani autoharness --list --std` output to `target/kani/` by @hiepnnguyentcu in https://github.com/model-checking/kani/pull/5278
* Keep `modifies` target indices when skipping zero-sized targets by @hiepnnguyentcu in https://github.com/model-checking/kani/pull/5279
* Fix ordering comparisons on symbolic booleans by @Tiramisu-Cake in https://github.com/model-checking/kani/pull/5234
* Valid-value checks: accept mutable casts from an array to its element type by @Tiramisu-Cake in https://github.com/model-checking/kani/pull/5235
* Compare unchecked shift distances as unsigned by @weiscadence in https://github.com/model-checking/kani/pull/5236
* Havoc slice modifies targets element by element by @Tiramisu-Cake in https://github.com/model-checking/kani/pull/5266
* Avoid building callee MIR when resolving calls for memory initialization checks by @Tiramisu-Cake in https://github.com/model-checking/kani/pull/5272
* Uninit checks: keep the state of unions captured by a closure by @Tiramisu-Cake in https://github.com/model-checking/kani/pull/5274
* Implement Arbitrary for Wrapping<T> and Saturating<T> by @bardiharborow in https://github.com/model-checking/kani/pull/5271
* Support thin raw pointer returns in contract stubs by @Tiramisu-Cake in https://github.com/model-checking/kani/pull/5267
* Apply loop contracts in generic functions instantiated with function pointers by @Tiramisu-Cake in https://github.com/model-checking/kani/pull/5265
* LLBC: report the target features rustc requires by @craftsoldier in https://github.com/model-checking/kani/pull/5254
* Build the aarch64 Linux release bundle on Ubuntu 22.04 by @lalvesl in https://github.com/model-checking/kani/pull/5261
* Stream CBMC JSON-UI result properties by @Tiramisu-Cake in https://github.com/model-checking/kani/pull/5268
* Resolve trait-object type arguments in contract target paths by @kasimte in https://github.com/model-checking/kani/pull/4986
* Follow core::ffi::c_char for char signedness on aarch64 by @calef in https://github.com/model-checking/kani/pull/5251
* Add `-Z print-formatting` to run the formatting code of the print macros by @feliperodri in https://github.com/model-checking/kani/pull/5313
* Uninit checks: regression tests for reads of uninitialized memory by @feliperodri in https://github.com/model-checking/kani/pull/5303
* Uninit checks: connect calls to coroutines like regular calls by @feliperodri in https://github.com/model-checking/kani/pull/5311
* Report a call through a missing vtable slot as unsupported by @feliperodri in https://github.com/model-checking/kani/pull/5310
* Fix kani::assert and kani::assume through function pointers by @jinyuanlu in https://github.com/model-checking/kani/pull/5361
* Document demonic non-determinism by @tautschnig in https://github.com/model-checking/kani/pull/3895
* Move the toolchain automation from nightlies to the 1.102 betas at the cap by @feliperodri in https://github.com/model-checking/kani/pull/5346
* Make Kani work on beta and stable toolchains by @feliperodri in https://github.com/model-checking/kani/pull/5347
* Upgrade the Rust toolchain from nightly-2026-11-23 to nightly-2026-12-18, the last nightly before the 1.102 fork by @feliperodri in https://github.com/model-checking/kani/pull/5344
* Upgrade the Rust toolchain from nightly-2026-12-18 to beta-2026-12-22, the first 1.102 beta by @feliperodri in https://github.com/model-checking/kani/pull/5396
* Check contract clauses and loop contracts for side effects by @feliperodri in https://github.com/model-checking/kani/pull/5372
* Add --only-instrument to write instrumented goto binaries by @lucasccordeiro in https://github.com/model-checking/kani/pull/5380
* Report a missing solver program instead of failing every property by @feliperodri in https://github.com/model-checking/kani/pull/5343
* Run every OS of the CBMC Latest nightly to the end by @feliperodri in https://github.com/model-checking/kani/pull/5359
* Detect recursion when checking a function contract by @feliperodri in https://github.com/model-checking/kani/pull/5337

### New Contributors
* @wodex1nhaoIeng made their first contribution in https://github.com/model-checking/kani/pull/4784
* @srivatsansamraj made their first contribution in https://github.com/model-checking/kani/pull/4793
* @kasimte made their first contribution in https://github.com/model-checking/kani/pull/4778
* @DanielEScherzer made their first contribution in https://github.com/model-checking/kani/pull/4845
* @NotAFlightRisk made their first contribution in https://github.com/model-checking/kani/pull/4878
* @trevordcampbell made their first contribution in https://github.com/model-checking/kani/pull/4875
* @acearyanarun made their first contribution in https://github.com/model-checking/kani/pull/4782
* @zjp-CN made their first contribution in https://github.com/model-checking/kani/pull/4312
* @Talha-Dmr made their first contribution in https://github.com/model-checking/kani/pull/4910
* @jadenfix made their first contribution in https://github.com/model-checking/kani/pull/5031
* @CYJ904 made their first contribution in https://github.com/model-checking/kani/pull/4991
* @sankalpsthakur made their first contribution in https://github.com/model-checking/kani/pull/5034
* @paulocsanz made their first contribution in https://github.com/model-checking/kani/pull/4996
* @v3risec made their first contribution in https://github.com/model-checking/kani/pull/5135
* @mvanhorn made their first contribution in https://github.com/model-checking/kani/pull/5152
* @Tiramisu-Cake made their first contribution in https://github.com/model-checking/kani/pull/5153
* @jadhavgaurav made their first contribution in https://github.com/model-checking/kani/pull/5012
* @frederickjjoubert made their first contribution in https://github.com/model-checking/kani/pull/5066
* @r-near made their first contribution in https://github.com/model-checking/kani/pull/5092
* @Kieran-Hulsman made their first contribution in https://github.com/model-checking/kani/pull/5008
* @sliedes made their first contribution in https://github.com/model-checking/kani/pull/5171
* @xiaoxiangmoe made their first contribution in https://github.com/model-checking/kani/pull/5256
* @hiepnnguyentcu made their first contribution in https://github.com/model-checking/kani/pull/5227
* @PedroVIOliv made their first contribution in https://github.com/model-checking/kani/pull/5275
* @bardiharborow made their first contribution in https://github.com/model-checking/kani/pull/5270
* @weiscadence made their first contribution in https://github.com/model-checking/kani/pull/5236
* @craftsoldier made their first contribution in https://github.com/model-checking/kani/pull/5254
* @lalvesl made their first contribution in https://github.com/model-checking/kani/pull/5261
* @calef made their first contribution in https://github.com/model-checking/kani/pull/5251
* @jinyuanlu made their first contribution in https://github.com/model-checking/kani/pull/5361
* @lucasccordeiro made their first contribution in https://github.com/model-checking/kani/pull/5380

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.68.0...kani-0.69.0

## [0.68.0]

### What's Changed
* Fixing the bug of moving (instead of cloning) the expression inside `old` of function contract   by @thanhnguyen-aws in https://github.com/model-checking/kani/pull/4513
* env: enable THP via env by @nmanthey in https://github.com/model-checking/kani/pull/4535
* Emit SARIF output for Code Scanning by @mizuki0x in https://github.com/model-checking/kani/pull/4547
* Fix incorrect kani::index example in loop-contracts documentation by @tautschnig in https://github.com/model-checking/kani/pull/4539
* Fix CBMC output parser panic when using SMT solvers by @tautschnig in https://github.com/model-checking/kani/pull/4540
* Fix float-to-int saturating cast bug by @tautschnig in https://github.com/model-checking/kani/pull/4541
* Fix workspace feature handling to filter features per-package by @tautschnig in https://github.com/model-checking/kani/pull/4545
* Fix atomic compare_exchange to return correct failure status by @tautschnig in https://github.com/model-checking/kani/pull/4542
* Create AGENTS.md to guide AI coding assistants by @tautschnig in https://github.com/model-checking/kani/pull/4543
* Fix stubbing bugs: FFI name resolution and generic parameter validation by @feliperodri in https://github.com/model-checking/kani/pull/4565
* Add pure expression inliner infrastructure for quantifier bodies by @feliperodri in https://github.com/model-checking/kani/pull/4567
* fix saturating float-to-int cast by @Rexicon226 in https://github.com/model-checking/kani/pull/4573
* Support arithmetic in quantifier predicates via pure expression inlining by @feliperodri in https://github.com/model-checking/kani/pull/4578
* Warn when quantifier range exceeds SAT solver threshold by @feliperodri in https://github.com/model-checking/kani/pull/4579
* Reject mutual recursion with `#[kani::recursion]` by @feliperodri in https://github.com/model-checking/kani/pull/4580
* Towards stubbing stabilization by @feliperodri in https://github.com/model-checking/kani/pull/4566
* Add `#[kani::loop_decreases]` for proving loop termination by @feliperodri in https://github.com/model-checking/kani/pull/4564
* Support stubbing trait method implementations by @feliperodri in https://github.com/model-checking/kani/pull/4587
* Fix floating-point remainder soundness and add soundness documentation by @feliperodri in https://github.com/model-checking/kani/pull/4570
* Implement stub sets for reusable stub groups by @feliperodri in https://github.com/model-checking/kani/pull/4594
* Support pointer arithmetic in quantifier predicates by @feliperodri in https://github.com/model-checking/kani/pull/4583
* Replace deprecated proc-macro-error2 with proc-macro2-diagnostics by @tautschnig in https://github.com/model-checking/kani/pull/4613
* Major-version update cargo dependencies by @tautschnig in https://github.com/model-checking/kani/pull/4615
* compiletest: start cargo-kani tests from a clean target directory by @tautschnig in https://github.com/model-checking/kani/pull/4614
* Emit explicit `contract::` symbols for functions with contracts by @tautschnig in https://github.com/model-checking/kani/pull/4612
* Update CBMC dependency to 6.10.0 by @tautschnig in https://github.com/model-checking/kani/pull/4619
* Bound each regression test's wall time to avoid unattributable hangs by @tautschnig in https://github.com/model-checking/kani/pull/4642
* Do not inject macro overrides into external dependencies by @tautschnig in https://github.com/model-checking/kani/pull/4666
* Run benchmark workflows on pull_request instead of pull_request_target by @tautschnig in https://github.com/model-checking/kani/pull/4664
* Fix loop-contract transform for post-#145513 deref temporaries by @tautschnig in https://github.com/model-checking/kani/pull/4659
* Fix unsound f128 -> i128 lower bound in float-to-int range check by @tautschnig in https://github.com/model-checking/kani/pull/4663
* Fix ICE on ConstantIndex projection of DST trailing slice field by @tautschnig in https://github.com/model-checking/kani/pull/4681
* Pass --compact-trace to CBMC for concrete playback by @tautschnig in https://github.com/model-checking/kani/pull/4680
* Do not fire unused_crate_dependencies on Kani's injected std extern by @tautschnig in https://github.com/model-checking/kani/pull/4689
* Implement Arbitrary for Rc<T> and Arc<T> by @tautschnig in https://github.com/model-checking/kani/pull/4697
* Add support for `volatile_copy_memory`, `volatile_copy_nonoverlapping_memory` and `volatile_set_memory` by @ivmat in https://github.com/model-checking/kani/pull/4672
* Fix codegen panic for calls through a function pointer returning `!` by @MavenRain in https://github.com/model-checking/kani/pull/4647
* Degrade constant fat pointers to unsupported DSTs instead of crashing by @tautschnig in https://github.com/model-checking/kani/pull/4704
* Add support for `unaligned_volatile_load` and `unaligned_volatile_store` by @ivmat in https://github.com/model-checking/kani/pull/4673
* Implement BoundedArbitrary for BTreeMap and BTreeSet by @hz2 in https://github.com/model-checking/kani/pull/4626
* Add `--export-json` for structured verification results by @yimingyinqwqq in https://github.com/model-checking/kani/pull/4472
* Force-load the kani crate so no_std crates work out of the box by @tautschnig in https://github.com/model-checking/kani/pull/4682
* Add --no-assert-overrides escape hatch for macro-override conflicts by @tautschnig in https://github.com/model-checking/kani/pull/4687
* Do not fail on crates that forbid(unstable_features) by @tautschnig in https://github.com/model-checking/kani/pull/4688
* Fix OffsetModel missing UB for offsets wrapping CBMC's pointer encoding by @tautschnig in https://github.com/model-checking/kani/pull/4671
* Fix ICE on non-literal `cover`/`assert`/`check` message expressions by @ivmat in https://github.com/model-checking/kani/pull/4711
* Codegen single-non-ZST-field constants with name-keyed struct fields by @tautschnig in https://github.com/model-checking/kani/pull/4724
* Emit a diagnostic for a misapplied checked size/align intrinsic marker by @MavenRain in https://github.com/model-checking/kani/pull/4648
* Dispatch clause-context calls to the check target to the original body by @tautschnig in https://github.com/model-checking/kani/pull/4709
* Add git revision and rustc version info to verbose version output by @tautschnig in https://github.com/model-checking/kani/pull/4466
* Add progress indicator and log file output for concise terminal output by @tautschnig in https://github.com/model-checking/kani/pull/4528
* Set kani-compiler's required rustc flags unconditionally by @lovesegfault in https://github.com/model-checking/kani/pull/4601
* Elide vacuous pointer checks on contract-closure capture loads by @tautschnig in https://github.com/model-checking/kani/pull/4715
* Do not assert dependency contracts for calls made by contract clauses by @tautschnig in https://github.com/model-checking/kani/pull/4710
* Add heuristic to order harness codegen by @AlexanderPortland in https://github.com/model-checking/kani/pull/4257
* Add a unified codegen cache by @AlexanderPortland in https://github.com/model-checking/kani/pull/4313
* Fail a zero-match harness filter before codegen and export by @ivmat in https://github.com/model-checking/kani/pull/4743
* Autoharness: assume safety invariants of generated values by @tautschnig in https://github.com/model-checking/kani/pull/4677
* Autoharness: support raw pointer arguments by @tautschnig in https://github.com/model-checking/kani/pull/4678
* Autoharness: support generic functions by @tautschnig in https://github.com/model-checking/kani/pull/4679
* Autoharness: support slice and string arguments (bounded) by @tautschnig in https://github.com/model-checking/kani/pull/4691
* Autoharness: support BoundedArbitrary argument types by @tautschnig in https://github.com/model-checking/kani/pull/4693
* Autoharness: do not synthesize Arbitrary for structs with reference fields by @tautschnig in https://github.com/model-checking/kani/pull/4694
* Autoharness: support smart pointers of compiler-derivable pointees by @tautschnig in https://github.com/model-checking/kani/pull/4698
* Add kani-maintainers team to CODEOWNERS by @feliperodri in https://github.com/model-checking/kani/pull/4740
* Run the CBMC-latest perf suite serially to stop runner OOMs by @feliperodri in https://github.com/model-checking/kani/pull/4742
* Check that fast math intrinsic results are finite by @feliperodri in https://github.com/model-checking/kani/pull/4730
* Autoharness: verify Debug and Display implementations by @tautschnig in https://github.com/model-checking/kani/pull/4701
* Autoharness: verify harnesses in parallel by default by @tautschnig in https://github.com/model-checking/kani/pull/4705
* Autoharness: per-parameter and trait-impl-derived generic instantiation by @tautschnig in https://github.com/model-checking/kani/pull/4706
* Autoharness: assume layout niches of generated scalar values by @tautschnig in https://github.com/model-checking/kani/pull/4716
* Repository cleanup: citation metadata, unused files, and CI docs by @feliperodri in https://github.com/model-checking/kani/pull/4741
* Autoharness: constructor-based value generation (--constructor-args) by @tautschnig in https://github.com/model-checking/kani/pull/4717
* Autoharness: mine constructor assertions into value filters by @tautschnig in https://github.com/model-checking/kani/pull/4718
* Autoharness: unbounded slice, mutable slice and Vec arguments by @tautschnig in https://github.com/model-checking/kani/pull/4721
* Autoharness: mine type invariants from a type's own assertions by @tautschnig in https://github.com/model-checking/kani/pull/4722
* Fix three constructor-discovery ICEs from the crates.io sweep by @tautschnig in https://github.com/model-checking/kani/pull/4725
* Keep completed results when --fail-fast aborts a run by @ivmat in https://github.com/model-checking/kani/pull/4744
* Link independent harness models in parallel by @M00NLIG7 in https://github.com/model-checking/kani/pull/4762
* Warn when the CBMC on PATH does not match the pinned version by @ivmat in https://github.com/model-checking/kani/pull/4723
* Autoharness: instantiate Fn-bounded type parameters with nondet closures by @tautschnig in https://github.com/model-checking/kani/pull/4726
* Derive the cargo output directory from cargo's reported artifacts by @feliperodri in https://github.com/model-checking/kani/pull/4766
* Fail verification when the solver backend drops quantifiers by @tautschnig in https://github.com/model-checking/kani/pull/4719
* Detect `stub_verified`/`Arbitrary` recursion at compile time by @feliperodri in https://github.com/model-checking/kani/pull/4571
* Fix compiler crash on slice-modifies verified stubs (#4748) by @feliperodri in https://github.com/model-checking/kani/pull/4749
* Skip ZST targets in loop_modifies assigns clause by @feliperodri in https://github.com/model-checking/kani/pull/4792
* Fix macOS CI: trust diffblue/cbmc tap for Homebrew 6.0+ by @Tianshu-Huang in https://github.com/model-checking/kani/pull/4785

### New Contributors
* @nmanthey made their first contribution in https://github.com/model-checking/kani/pull/4535
* @mizuki0x made their first contribution in https://github.com/model-checking/kani/pull/4547
* @Rexicon226 made their first contribution in https://github.com/model-checking/kani/pull/4573
* @ivmat made their first contribution in https://github.com/model-checking/kani/pull/4672
* @MavenRain made their first contribution in https://github.com/model-checking/kani/pull/4647
* @hz2 made their first contribution in https://github.com/model-checking/kani/pull/4626
* @yimingyinqwqq made their first contribution in https://github.com/model-checking/kani/pull/4472
* @lovesegfault made their first contribution in https://github.com/model-checking/kani/pull/4601
* @M00NLIG7 made their first contribution in https://github.com/model-checking/kani/pull/4762
* @Tianshu-Huang made their first contribution in https://github.com/model-checking/kani/pull/4785

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.67.0...kani-0.68.0

## [0.67.0]

### What's Changed
* Gracefully fail when compiling structs with too large array by @tautschnig in https://github.com/model-checking/kani/pull/4461
* fix: Make kani attribute nameres work with generic args having `::` by @ShoyuVanilla in https://github.com/model-checking/kani/pull/4427
* NixOS: patch binaries if the dynamic linker is a stub by @GrigorenkoPV in https://github.com/model-checking/kani/pull/4413
* Update charon submodule by 15 commits by @tautschnig in https://github.com/model-checking/kani/pull/4464
* Arrays with more than 64 elements no longer cause spurious failures by @tautschnig in https://github.com/model-checking/kani/pull/4470
* docs: Correct `default-unwind` Cargo.toml examples by @hashcatHitman in https://github.com/model-checking/kani/pull/4496
* Add a section with recommended setup for Rust Analyzer by @zhassan-aws in https://github.com/model-checking/kani/pull/4504
* Upgrade Rust toolchain to 2025-11-21 by @tautschnig, @zhassan-aws

### New Contributors
* @hashcatHitman made their first contribution in https://github.com/model-checking/kani/pull/4496

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.66.0...kani-0.67.0

## [0.66.0]

### Breaking Changes
* Fail if stub verified doesn't have a contract harness by @carolynzech in https://github.com/model-checking/kani/pull/4295

### What's Changed
* Add loop invariant support for `while let` loop  by @thanhnguyen-aws in https://github.com/model-checking/kani/pull/4279
* Update README by @carolynzech in https://github.com/model-checking/kani/pull/4291
* Kani Book Documentation Improvements by @carolynzech in https://github.com/model-checking/kani/pull/4296
* Share body cache between harnesses within a codegen unit by @AlexanderPortland in https://github.com/model-checking/kani/pull/4276
* Add loop-contracts support for `for` loop by @thanhnguyen-aws in https://github.com/model-checking/kani/pull/4143
* RFC: Partitioned proofs by @AlexanderPortland in https://github.com/model-checking/kani/pull/4228
* Handle const generics in stubbing code by @zhassan-aws in https://github.com/model-checking/kani/pull/4323
* Replace fxhash with rustc-hash by @zhassan-aws in https://github.com/model-checking/kani/pull/4341
* Fix LLBC regressions by @zhassan-aws in https://github.com/model-checking/kani/pull/4338
* Combo of small performance changes by @AlexanderPortland in https://github.com/model-checking/kani/pull/4314
* Implement BoundedArbitrary for boxed slices by @zhassan-aws in https://github.com/model-checking/kani/pull/4340
* Autoharness: use SHA-1 to produce codegen unit file names by @tautschnig in https://github.com/model-checking/kani/pull/4370
* Update attributes.md by @0xsecaas in https://github.com/model-checking/kani/pull/4376
* Switch macos-13 CI jobs to macos-15-intel by @tautschnig in https://github.com/model-checking/kani/pull/4442
* Incrementally update charon submodule with LLBC backend adaptations by @tautschnig in https://github.com/model-checking/kani/pull/4445
* Rust toolchain upgraded to 2025-11-05 by @carolynzech, @tautschnig, @thanhnguyen-aws, @zhassan-aws

### New Contributors
* @0xsecaas made their first contribution in https://github.com/model-checking/kani/pull/4376

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.65.0...kani-0.66.0

## [0.65.0]

### Breaking Changes
* Removed unstable list feature and default memory checks by @carolynzech in https://github.com/model-checking/kani/pull/4258

### Major Changes
* Added support for a few SMT solvers (bitwuzla, cvc5, and z3) as solver attribute values (**not** packaged with Kani) by @tautschnig in https://github.com/model-checking/kani/pull/4218
* Improved support for contracts and stubs in trait implementations, expanding verification capabilities for trait-based code by @carolynzech in https://github.com/model-checking/kani/pull/4250
* Added new `--prove-safety-only` option for focused safety verification, allowing you to concentrate on memory safety and undefined behavior detection by @tautschnig in https://github.com/model-checking/kani/pull/4239
* Extended autoharness support to handle references, making it easier to automatically generate verification harnesses by @tautschnig in https://github.com/model-checking/kani/pull/4234
* Multiple performance improvements including parallel goto binary writing, lazy debug info evaluation, and optimized quantifier handling for faster verification times

### What's Changed
* Fixed issue related to the handling of contract closures which was preventing writing contracts for functions that return mutable references by @vonaka in https://github.com/model-checking/kani/pull/4151
* Relaxed the constraint on the pointer type for Kani's memory predicates by @tautschnig in https://github.com/model-checking/kani/pull/4193
* Changed the model for `ptr_offset_from` to enhance verification performance by @tautschnig in https://github.com/model-checking/kani/pull/4180
* Fixed assign clause inference bug for nested loops by @thanhnguyen-aws in https://github.com/model-checking/kani/pull/4179
* Fixed crash when using multiple quantifiers in one proof by @thanhnguyen-aws in https://github.com/model-checking/kani/pull/4221
* Added support for Cargo.toml's default-members configuration by @tautschnig in https://github.com/model-checking/kani/pull/4201
* Improved memset handling to avoid zero-count invocations by @tautschnig in https://github.com/model-checking/kani/pull/4205
* Enhanced safety by disabling debug assertions under prove-safety-only by @tautschnig in https://github.com/model-checking/kani/pull/4262
* Enhanced performance with parallel goto binary writing by @AlexanderPortland in https://github.com/model-checking/kani/pull/4236
* Improved quantifier handling performance by avoiding irrelevant symbol updates by @AlexanderPortland in https://github.com/model-checking/kani/pull/4268
* Enhanced performance with lazy debug info evaluation by @AlexanderPortland in https://github.com/model-checking/kani/pull/4269
* Improved MIR constant handling by marking them as static constants by @vonaka in https://github.com/model-checking/kani/pull/4233

### New Contributors
* @vonaka made their first contribution in https://github.com/model-checking/kani/pull/4151

### Version Updates
* Updated to Rust edition 2024 by @tautschnig in https://github.com/model-checking/kani/pull/4197
* Rust toolchain upgraded to 2025-08-06 by @tautschnig and @thanhnguyen-aws
* Updated CBMC dependency to 6.7.1 by @tautschnig in https://github.com/model-checking/kani/pull/4178

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.64.0...kani-0.65.0

## [0.64.0]

### Major Changes
* Add support for loop modifies in loop contracts by @thanhnguyen-aws in https://github.com/model-checking/kani/pull/4174
* Autoharness: Derive `Arbitrary` for structs and enums by @carolynzech in https://github.com/model-checking/kani/pull/4167, https://github.com/model-checking/kani/pull/4194
* Remove `assess` subcommand by @carolynzech in https://github.com/model-checking/kani/pull/4111

### What's Changed
* Fix static union value crash by @thanhnguyen-aws in https://github.com/model-checking/kani/pull/4112
* Fix loop invariant historical variables bug by @thanhnguyen-aws in https://github.com/model-checking/kani/pull/4150
* Update quantifiers' documentation by @thanhnguyen-aws in https://github.com/model-checking/kani/pull/4142
* Optimize goto binary exporting in `cprover_bindings` by @AlexanderPortland in https://github.com/model-checking/kani/pull/4148
* Add the option to generate performance flamegraphs by @AlexanderPortland in https://github.com/model-checking/kani/pull/4138
* Introduce compiler timing script & CI job by @AlexanderPortland in https://github.com/model-checking/kani/pull/4154
* Optimize reachability with non-mutating global passes by @AlexanderPortland in https://github.com/model-checking/kani/pull/4177
* Stub panics during MIR transformation by @AlexanderPortland in https://github.com/model-checking/kani/pull/4169
* BoundedArbitrary: Handle enums with zero or one variants by @zhassan-aws in https://github.com/model-checking/kani/pull/4171
* Upgrade toolchain to 2025-07-02 by @carolynzech, @tautschnig in https://github.com/model-checking/kani/pull/4195

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.63.0...kani-0.64.0

## [0.63.0]

### Breaking Changes
* Finish deprecating `--enable-unstable`, `--restrict-vtable`, and `--write-json-symtab` by @carolynzech in https://github.com/model-checking/kani/pull/4110

### Major Changes
* Add support for quantifiers by @qinheping in https://github.com/model-checking/kani/pull/3993

### What's Changed
* Improvements to autoharness feature:
  * Autoharness argument validation: only error on `--quiet` if `--list` was passed by @carolynzech in https://github.com/model-checking/kani/pull/4069
  * Autoharness: change `pattern` options to accept regexes by @carolynzech in https://github.com/model-checking/kani/pull/4144
* Target feature changes:
  * Enable target features: x87 and sse2 by @thanhnguyen-aws in https://github.com/model-checking/kani/pull/4062
  * Set target features depending on the target architecture by @zhassan-aws in https://github.com/model-checking/kani/pull/4127
* Support for quantifiers:
  * Fix the error that Kani panics when there is no external parameter in quantifier's closure. by @thanhnguyen-aws in https://github.com/model-checking/kani/pull/4088
  * Gate quantifiers behind an experimental feature by @thanhnguyen-aws in https://github.com/model-checking/kani/pull/4141
* Other:
  * Fix the bug: Loop contracts are not composable with function contracts by @thanhnguyen-aws in https://github.com/model-checking/kani/pull/3979
  * Add setup scripts for Ubuntu 20.04 by @zhassan-aws in https://github.com/model-checking/kani/pull/4082
  * Use our toolchain when invoking `cargo metadata` by @carolynzech in https://github.com/model-checking/kani/pull/4090
  * Fix a bug codegening `SwitchInt`s with only an otherwise branch by @bkirwi in https://github.com/model-checking/kani/pull/4095
  * Update `kani::mem` pointer validity documentation by @carolynzech in https://github.com/model-checking/kani/pull/4092
  * Add support for edition 2018 crates using assert! (Fixes #3717) by @sintemal in https://github.com/model-checking/kani/pull/4096
  * Handle generic defaults in BoundedArbitrary derives by @zhassan-aws in https://github.com/model-checking/kani/pull/4117
  * `ty_mangled_name`: only use non-mangled name if `-Zcffi` is enabled. by @carolynzech in https://github.com/model-checking/kani/pull/4114
  * Improve Help Menu by @carolynzech in https://github.com/model-checking/kani/pull/4109
  * Start stabilizing `--jobs` and `list`; deprecate default memory checks by @carolynzech in https://github.com/model-checking/kani/pull/4108
  * Refactor simd_bitmask to reduce the number of iterations by @zhassan-aws in https://github.com/model-checking/kani/pull/4129
  * Improve linking error output for `#[no_std]` crates by @AlexanderPortland in https://github.com/model-checking/kani/pull/4126
  * Rust toolchain upgraded to 2025-06-03 by @carolynzech @thanhnguyen-aws @zhassan-aws

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.62.0...kani-0.63.0

## [0.62.0]

### What's Changed
* Disable llbc feature by default by @zhassan-aws in https://github.com/model-checking/kani/pull/3980
* Add an option to skip codegen by @zhassan-aws in https://github.com/model-checking/kani/pull/4002
* Add support for loop-contract historic values by @thanhnguyen-aws in https://github.com/model-checking/kani/pull/3951
* Clarify Rust intrinsic assumption error message by @carolynzech in https://github.com/model-checking/kani/pull/4015
* Autoharness: enable function-contracts and loop-contracts features by default by @carolynzech in https://github.com/model-checking/kani/pull/4016
* Autoharness: Harness Generation Improvements by @carolynzech in https://github.com/model-checking/kani/pull/4017
* Add support for Loop-loops by @thanhnguyen-aws in https://github.com/model-checking/kani/pull/4011
* Clarify installation instructions by @zhassan-aws in https://github.com/model-checking/kani/pull/4023
* Fix the bug of while loop invariant contains no local variables by @thanhnguyen-aws in https://github.com/model-checking/kani/pull/4022
* List Subcommand: include crate name by @carolynzech in https://github.com/model-checking/kani/pull/4024
* Autoharness: Update Filtering Options by @carolynzech in https://github.com/model-checking/kani/pull/4025
* Introduce BoundedArbitrary trait and macro for bounded proofs by @sgpthomas in https://github.com/model-checking/kani/pull/4000
* Support `trait_upcasting` by @clubby789 in https://github.com/model-checking/kani/pull/4001
* Analyze unsafe code reachability by @carolynzech in https://github.com/model-checking/kani/pull/4037
* Scanner: log crate-level visibility of functions by @tautschnig in https://github.com/model-checking/kani/pull/4041
* Autoharness: exit code 1 upon harness failure by @carolynzech in https://github.com/model-checking/kani/pull/4043
* Overflow operators can also be used with vectors by @tautschnig in https://github.com/model-checking/kani/pull/4049
* Remove bool typedef by @zhassan-aws in https://github.com/model-checking/kani/pull/4058
* Update CBMC dependency to 6.6.0 by @qinheping in https://github.com/model-checking/kani/pull/4050
* Automatic toolchain upgrade to nightly-2025-04-24 by @zhassan-aws in https://github.com/model-checking/kani/pull/4042

## New Contributors
* @sgpthomas made their first contribution in https://github.com/model-checking/kani/pull/4000
* @clubby789 made their first contribution in https://github.com/model-checking/kani/pull/4001

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.61.0...kani-0.62.0

## [0.61.0]

### What's Changed
* Make `is_inbounds` public by @rajath-mk in https://github.com/model-checking/kani/pull/3958
* Finish adding support for `f16` and `f128` by @carolynzech in https://github.com/model-checking/kani/pull/3943
* Support user overrides of Rust built-ins by @tautschnig in https://github.com/model-checking/kani/pull/3945
* Add support for anonymous nested statics by @carolynzech in https://github.com/model-checking/kani/pull/3953
* Add support for struct field access in loop contracts by @thanhnguyen-aws in https://github.com/model-checking/kani/pull/3970
* Autoharness: Don't panic on `_` argument by @carolynzech in https://github.com/model-checking/kani/pull/3942
* Autoharness: improve metdata printed to terminal and enable standard library application by @carolynzech in https://github.com/model-checking/kani/pull/3948, https://github.com/model-checking/kani/pull/3952, https://github.com/model-checking/kani/pull/3971
* Upgrade toolchain to nightly-2025-04-03 by @qinheping, @tautschnig, @zhassan-aws, @carolynzech in https://github.com/model-checking/kani/pull/3988
* Update CBMC dependency to 6.5.0 by @tautschnig in https://github.com/model-checking/kani/pull/3936

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.60.0...kani-0.61.0

## [0.60.0]

### Breaking Changes
* Remove Ubuntu 20.04 CI usage by @tautschnig in https://github.com/model-checking/kani/pull/3918

### Major Changes
* Autoharness Subcommand by @carolynzech in https://github.com/model-checking/kani/pull/3874

### What's Changed
* Fast fail option - Stop verification process as soon as one failure is observed by @rajath-mk in https://github.com/model-checking/kani/pull/3879
* Fail verification for UB regardless of whether `#[should_panic]` is enabled by @tautschnig in https://github.com/model-checking/kani/pull/3860
* Support concrete playback for arrays of length 65 or greater by @carolynzech in https://github.com/model-checking/kani/pull/3888
* Remove isize overflow check for zst offsets by @carolynzech in https://github.com/model-checking/kani/pull/3897
* Support concrete playback for arrays of length 65 or greater by @carolynzech in https://github.com/model-checking/kani/pull/3888
* Autoharness Misc. Improvements by @carolynzech in https://github.com/model-checking/kani/pull/3922
* Update toolchain to 2025-03-02 by @remi-delmas-3000 @carolynzech @thanhnguyen-aws @zhassan-aws and @tautschnig

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.59.0...kani-0.60.0

## [0.59.0]

### Breaking Changes
* Deprecate `--enable-unstable` and `--restrict-vtable` by @celinval in https://github.com/model-checking/kani/pull/3859
* Do not report arithmetic overflow for floating point operations that produce +/-Inf by @rajath-mk in https://github.com/model-checking/kani/pull/3873

### What's Changed
* Fix validity checks for `char` by @celinval in https://github.com/model-checking/kani/pull/3853
* Support verifying contracts/stubs for generic types with multiple inherent implementations by @carolynzech in https://github.com/model-checking/kani/pull/3829
* Allow multiple stub_verified annotations, but check for duplicate targets by @remi-delmas-3000 in https://github.com/model-checking/kani/pull/3808
* Fix crash if a function pointer is created but never used by @celinval in https://github.com/model-checking/kani/pull/3862
* Fix transmute codegen when sizes are different by @celinval in https://github.com/model-checking/kani/pull/3861
* Stub linker to avoid missing symbols errors by @celinval in https://github.com/model-checking/kani/pull/3858
* Toolchain upgrade to nightly-2025-01-28 by @feliperodri @tautschnig

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.58.0...kani-0.59.0

## [0.58.0]

### Major/Breaking Changes
* Improve `--jobs` UI by @carolynzech in https://github.com/model-checking/kani/pull/3790
* Generate contracts of dependencies as assertions by @carolynzech in https://github.com/model-checking/kani/pull/3802
* Add UB checks for ptr_offset_from* intrinsics by @celinval in https://github.com/model-checking/kani/pull/3757

### What's Changed
* Include manifest-path when checking if packages are in the workspace by @qinheping in https://github.com/model-checking/kani/pull/3819
* Update kissat to v4.0.1 by @remi-delmas-3000 in https://github.com/model-checking/kani/pull/3791
* Rust toolchain upgraded to 2025-01-07 by @remi-delmas-3000 @zhassan-aws

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.57.0...kani-0.58.0

## [0.57.0]

### Major Changes
* `kani-cov`: A coverage tool for Kani by @adpaco-aws in https://github.com/model-checking/kani/pull/3121
* Add a timeout option by @zhassan-aws in https://github.com/model-checking/kani/pull/3649
* Loop Contracts Annotation for While-Loop by @qinheping in https://github.com/model-checking/kani/pull/3151
* Harness output individual files by @Alexander-Aghili in https://github.com/model-checking/kani/pull/3360
* Enable support for Ubuntu 24.04 by @tautschnig in https://github.com/model-checking/kani/pull/3758

### Breaking Changes
* Make `kani::check` private by @celinval in https://github.com/model-checking/kani/pull/3614
* Remove symtab json support by @celinval in https://github.com/model-checking/kani/pull/3695
* Remove CBMC viewer and visualize option by @zhassan-aws in https://github.com/model-checking/kani/pull/3699
* Dropping support for Ubuntu 18.04 / AL2. by @thanhnguyen-aws in https://github.com/model-checking/kani/pull/3744

### What's Changed
* Remove the overflow checks for wrapping_offset by @zhassan-aws in https://github.com/model-checking/kani/pull/3589
* Support fully-qualified --package arguments by @celinval in https://github.com/model-checking/kani/pull/3593
* Implement proper function pointer handling for validity checks by @celinval in https://github.com/model-checking/kani/pull/3606
* Add fn that checks pointers point to same allocation by @celinval in https://github.com/model-checking/kani/pull/3583
* [Lean back-end] Preserve variable names by @zhassan-aws in https://github.com/model-checking/kani/pull/3560
* Emit an error when proof_for_contract function is not found by @zhassan-aws in https://github.com/model-checking/kani/pull/3609
* [Lean back-end] Rename user-facing options from Aeneas to Lean by @zhassan-aws in https://github.com/model-checking/kani/pull/3630
* Fix ICE due to mishandling of Aggregate rvalue for raw pointers to trait objects by @carolynzech in https://github.com/model-checking/kani/pull/3636
* Fix loop contracts transformation when loops in branching by @qinheping in https://github.com/model-checking/kani/pull/3640
* Move any_slice_from_array to kani_core by @qinheping in https://github.com/model-checking/kani/pull/3646
* Implement `Arbitrary` for `Range*` by @c410-f3r in https://github.com/model-checking/kani/pull/3666
* Add support for float_to_int_unchecked by @zhassan-aws in https://github.com/model-checking/kani/pull/3660
* Change `same_allocation` to accept wide pointers by @celinval in https://github.com/model-checking/kani/pull/3684
* Derive `Arbitrary` for enums with a single variant by @AlgebraicWolf in https://github.com/model-checking/kani/pull/3692
* Apply loop contracts only if there exists some usage by @qinheping in https://github.com/model-checking/kani/pull/3694
* Add support for f16 and f128 in float_to_int_unchecked intrinsic by @zhassan-aws in https://github.com/model-checking/kani/pull/3701
* Fix codegen for rvalue aggregate raw pointer to an adt with slice tail by @carolynzech in https://github.com/model-checking/kani/pull/3644
* Improve Kani handling of function markers by @celinval in https://github.com/model-checking/kani/pull/3718
* Enable contracts for const generic functions by @qinheping in https://github.com/model-checking/kani/pull/3726
* List Subcommand Improvements by @carolynzech in https://github.com/model-checking/kani/pull/3729
* [Lean back-end] add support for enum, struct, tuple in llbc backend by @thanhnguyen-aws in https://github.com/model-checking/kani/pull/3721
* Fix issues with how we compute DST size by @celinval in https://github.com/model-checking/kani/pull/3687
* Fix size and alignment computation for intrinsics by @celinval in https://github.com/model-checking/kani/pull/3734
* Add a Kani function that checks if the range of a float is valid for conversion to int by @zhassan-aws in https://github.com/model-checking/kani/pull/3742
* Add out of bounds check for `offset` intrinsics by @celinval in https://github.com/model-checking/kani/pull/3755
* Automatic upgrade of CBMC from 6.3.1 to 6.4.1
* Rust toolchain upgraded to nightly-2024-12-15 by @zhassan-aws @carolynzech @qinheping @celinval @tautschnig

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.56.0...kani-0.57.0

## [0.56.0]

### Major/Breaking Changes

* Remove obsolete linker options (`--mir-linker` and `--legacy-linker`) by @zhassan-aws in https://github.com/model-checking/kani/pull/3559
* List Subcommand by @carolynzech in https://github.com/model-checking/kani/pull/3523
* Deprecate `kani::check` by @celinval in https://github.com/model-checking/kani/pull/3557

### What's Changed

* Enable stubbing and function contracts for primitive types by @celinval in https://github.com/model-checking/kani/pull/3496
* Instrument validity checks for pointer to reference casts for slices and str's by @zhassan-aws in https://github.com/model-checking/kani/pull/3513
* Fail compilation if `proof_for_contract` is added to generic function by @carolynzech in https://github.com/model-checking/kani/pull/3522
* Fix storing coverage data in cargo projects by @adpaco-aws in https://github.com/model-checking/kani/pull/3527
* Add experimental API to generate arbitrary pointers by @celinval in https://github.com/model-checking/kani/pull/3538
* Running `verify-std` no longer changes Cargo files by @celinval in https://github.com/model-checking/kani/pull/3577
* Add an LLBC backend by @zhassan-aws in https://github.com/model-checking/kani/pull/3514
* Fix the computation of the number of bytes of a pointer offset by @zhassan-aws in https://github.com/model-checking/kani/pull/3584
* Rust toolchain upgraded to nightly-2024-10-03 by @qinheping @tautschnig @celinval
* CBMC upgraded to 6.3.1 by @tautschnig in https://github.com/model-checking/kani/pull/3537

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.55.0...kani-0.56.0

## [0.55.0]

### Major/Breaking Changes
* Coverage reporting in Kani is now source-based instead of line-based.
Consequently, the unstable `-Zline-coverage` flag has been replaced with a `-Zsource-coverage` one.
Check the [Source-Coverage RFC](https://model-checking.github.io/kani/rfc/rfcs/0011-source-coverage.html) for more details.
* Several improvements were made to the memory initialization checks. The current state is summarized in https://github.com/model-checking/kani/issues/3300. We welcome your feedback!

### What's Changed
* Update CBMC build instructions for Amazon Linux 2 by @tautschnig in https://github.com/model-checking/kani/pull/3431
* Implement memory initialization state copy functionality by @artemagvanian in https://github.com/model-checking/kani/pull/3350
* Make points-to analysis handle all intrinsics explicitly by @artemagvanian in https://github.com/model-checking/kani/pull/3452
* Avoid corner-cases by grouping instrumentation into basic blocks and using backward iteration by @artemagvanian in https://github.com/model-checking/kani/pull/3438
* Fix ICE due to mishandling of Aggregate rvalue for raw pointers to `str` by @celinval in https://github.com/model-checking/kani/pull/3448
* Basic support for memory initialization checks for unions by @artemagvanian in https://github.com/model-checking/kani/pull/3444
* Adopt Rust's source-based code coverage instrumentation by @adpaco-aws in https://github.com/model-checking/kani/pull/3119
* Extra tests and bug fixes to the delayed UB instrumentation by @artemagvanian in https://github.com/model-checking/kani/pull/3419
* Partially integrate uninit memory checks into `verify_std` by @artemagvanian in https://github.com/model-checking/kani/pull/3470
* Rust toolchain upgraded to `nightly-2024-09-03` by @jaisnan @carolynzech 

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.54.0...kani-0.55.0

## [0.54.0]

### Major Changes
* We added support for slices in the `#[kani::modifies(...)]` clauses when using function contracts.
* We introduce an `#[safety_constraint(...)]` attribute helper for the `Arbitrary` and `Invariant` macros.
* We enabled support for concrete playback for harness that contains stubs or function contracts.
* We added support for log2*, log10*, powif*, fma*, and sqrt* intrisincs.

### Breaking Changes
* The `-Z ptr-to-ref-cast-checks` option has been removed, and pointer validity checks when casting raw pointers to references are now run by default.

## What's Changed
* Make Kani reject mutable pointer casts if padding is incompatible and memory initialization is checked by @artemagvanian in https://github.com/model-checking/kani/pull/3332
* Fix visibility of some Kani intrinsics by @artemagvanian in https://github.com/model-checking/kani/pull/3323
* Function Contracts: Modify Slices by @pi314mm in https://github.com/model-checking/kani/pull/3295
* Support for disabling automatically generated pointer checks to avoid reinstrumentation by @artemagvanian in https://github.com/model-checking/kani/pull/3344
* Add support for global transformations by @artemagvanian in https://github.com/model-checking/kani/pull/3348
* Enable an `#[safety_constraint(...)]` attribute helper for the `Arbitrary` and `Invariant` macros by @adpaco-aws in https://github.com/model-checking/kani/pull/3283
* Fix contract handling of promoted constants and constant static by @celinval in https://github.com/model-checking/kani/pull/3305
* Bump CBMC Viewer to 3.9 by @tautschnig in https://github.com/model-checking/kani/pull/3373
* Update to CBMC version 6.1.1 by @tautschnig in https://github.com/model-checking/kani/pull/2995
* Define a struct-level `#[safety_constraint(...)]` attribute by @adpaco-aws in https://github.com/model-checking/kani/pull/3270
* Enable concrete playback for contract and stubs by @celinval in https://github.com/model-checking/kani/pull/3389
* Add code scanner tool by @celinval in https://github.com/model-checking/kani/pull/3120
* Enable contracts in associated functions by @celinval in https://github.com/model-checking/kani/pull/3363
* Enable log2*, log10* intrinsics by @tautschnig in https://github.com/model-checking/kani/pull/3001
* Enable powif* intrinsics by @tautschnig in https://github.com/model-checking/kani/pull/2999
* Enable fma* intrinsics by @tautschnig in https://github.com/model-checking/kani/pull/3002
* Enable sqrt* intrinsics by @tautschnig in https://github.com/model-checking/kani/pull/3000
* Remove assigns clause for ZST pointers by @carolynzech in https://github.com/model-checking/kani/pull/3417
* Instrumentation for delayed UB stemming from uninitialized memory by @artemagvanian in https://github.com/model-checking/kani/pull/3374
* Unify kani library and kani core logic by @jaisnan in https://github.com/model-checking/kani/pull/3333
* Stabilize pointer-to-reference cast validity checks by @artemagvanian in https://github.com/model-checking/kani/pull/3426
* Rust toolchain upgraded to `nightly-2024-08-07` by @jaisnan @qinheping @tautschnig @feliperodri

## New Contributors
* @carolynzech made their first contribution in https://github.com/model-checking/kani/pull/3387

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.53.0...kani-0.54.0

## [0.53.0]

### Major Changes
* The `--visualize` option is being deprecated and will be removed in a future release. Consider using the `--concrete-playback` option instead.
* The `-Z ptr-to-ref-cast-checks` option is being introduced to check pointer validity when casting raw pointers to references. The feature is currently behind an unstable flag but is expected to be stabilized in a future release once remaining performance issues have been resolved.
* The `-Z uninit-checks` option is being introduced to check memory initialization. The feature is currently behind an unstable flag and also requires the `-Z ghost-state` option.

### Breaking Changes
* Remove support for the unstable argument `--function` by @celinval in https://github.com/model-checking/kani/pull/3278
* Remove deprecated `--enable-stubbing` by @celinval in https://github.com/model-checking/kani/pull/3309

### What's Changed

* Change ensures into closures by @pi314mm in https://github.com/model-checking/kani/pull/3207
* (Re)introduce `Invariant` trait by @adpaco-aws in https://github.com/model-checking/kani/pull/3190
* Remove empty box creation from contracts impl by @celinval in https://github.com/model-checking/kani/pull/3233
* Add a new verify-std subcommand to Kani by @celinval in https://github.com/model-checking/kani/pull/3231
* Inject pointer validity check when casting raw pointers to references by @artemagvanian in https://github.com/model-checking/kani/pull/3221
* Do not turn trivially diverging loops into assume(false) by @tautschnig in https://github.com/model-checking/kani/pull/3223
* Fix "unused mut" warnings created by generated code. by @jsalzbergedu in https://github.com/model-checking/kani/pull/3247
* Refactor stubbing so Kani compiler only invoke rustc once per crate by @celinval in https://github.com/model-checking/kani/pull/3245
* Use cfg=kani_host for host crates by @tautschnig in https://github.com/model-checking/kani/pull/3244
* Add intrinsics and Arbitrary support for no_core by @jaisnan in https://github.com/model-checking/kani/pull/3230
* Contracts: Avoid attribute duplication and `const` function generation for constant function by @celinval in https://github.com/model-checking/kani/pull/3255
* Fix contract of constant fn with effect feature by @celinval in https://github.com/model-checking/kani/pull/3259
* Fix typed_swap for ZSTs by @tautschnig in https://github.com/model-checking/kani/pull/3256
* Add a `#[derive(Invariant)]` macro by @adpaco-aws in https://github.com/model-checking/kani/pull/3250
* Contracts: History Expressions via "old" monad by @pi314mm in https://github.com/model-checking/kani/pull/3232
* Function Contracts: remove instances of _renamed by @pi314mm in https://github.com/model-checking/kani/pull/3274
* Deprecate `--visualize` in favor of concrete playback by @celinval in https://github.com/model-checking/kani/pull/3281
* Fix operand in fat pointer comparison by @pi314mm in https://github.com/model-checking/kani/pull/3297
* Function Contracts: Closure Type Inference by @pi314mm in https://github.com/model-checking/kani/pull/3307
* Add support for f16 and f128 for toolchain upgrade to 6/28 by @jaisnan in https://github.com/model-checking/kani/pull/3306
* Towards Proving Memory Initialization by @artemagvanian in https://github.com/model-checking/kani/pull/3264
* Rust toolchain upgraded to `nightly-2024-07-01` by @tautschnig @celinval @jaisnan @adpaco-aws

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.52.0...kani-0.53.0

## [0.52.0]

## What's Changed
* New section about linter configuraton checking in the doc by @remi-delmas-3000 in https://github.com/model-checking/kani/pull/3198
* Fix `{,e}println!()` by @GrigorenkoPV in https://github.com/model-checking/kani/pull/3209
* Contracts for a few core functions by @celinval in https://github.com/model-checking/kani/pull/3107
* Add simple API for shadow memory by @zhassan-aws in https://github.com/model-checking/kani/pull/3200
* Upgrade Rust toolchain to 2024-05-28 by @zhassan-aws @remi-delmas-3000 @qinheping

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.51.0...kani-0.52.0

## [0.51.0]

### What's Changed

* Do not assume that ZST-typed symbols refer to unique objects by @tautschnig in https://github.com/model-checking/kani/pull/3134
* Remove `kani::Arbitrary` from the `modifies` contract instrumentation by @feliperodri in https://github.com/model-checking/kani/pull/3169
* Emit source locations whenever possible to ease debugging and coverage reporting by @tautschnig in https://github.com/model-checking/kani/pull/3173
* Rust toolchain upgraded to `nightly-2024-04-21` by @celinval


**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.50.0...kani-0.51.0


## [0.50.0]

### Major Changes
* Fix compilation issue with proc_macro2  (v1.0.80+) and Kani v0.49.0
(https://github.com/model-checking/kani/issues/3138).

### What's Changed
* Implement valid value check for `write_bytes` by @celinval in
https://github.com/model-checking/kani/pull/3108
* Rust toolchain upgraded to 2024-04-15 by @tautschnig @celinval

**Full Changelog**:
https://github.com/model-checking/kani/compare/kani-0.49.0...kani-0.50.0

## [0.49.0]

### What's Changed
* Disable removal of storage markers by @zhassan-aws in https://github.com/model-checking/kani/pull/3083
* Ensure storage markers are kept in std code by @zhassan-aws in https://github.com/model-checking/kani/pull/3080
* Implement validity checks by @celinval in https://github.com/model-checking/kani/pull/3085
* Allow modifies clause for verification only by @feliperodri in https://github.com/model-checking/kani/pull/3098
* Add optional scatterplot to benchcomp output by @tautschnig in https://github.com/model-checking/kani/pull/3077
* Expand ${var} in benchcomp variant `env` by @karkhaz in https://github.com/model-checking/kani/pull/3090
* Add `benchcomp filter` command by @karkhaz in https://github.com/model-checking/kani/pull/3105
* Upgrade Rust toolchain to 2024-03-29 by @zhassan-aws @celinval @adpaco-aws @feliperodri

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.48.0...kani-0.49.0

## [0.48.0]

### Major Changes
* We fixed a soundness bug that in some cases may cause Kani to not detect a use-after-free issue in https://github.com/model-checking/kani/pull/3063

### What's Changed
* Fix `codegen_atomic_binop` for `atomic_ptr` by @qinheping in https://github.com/model-checking/kani/pull/3047
* Retrieve info for recursion tracker reliably by @feliperodri in https://github.com/model-checking/kani/pull/3045
* Add `--use-local-toolchain` to Kani setup by @jaisnan in https://github.com/model-checking/kani/pull/3056
* Replace internal reverse_postorder by a stable one by @celinval in https://github.com/model-checking/kani/pull/3064
* Add option to override `--crate-name` from `kani` by @adpaco-aws in https://github.com/model-checking/kani/pull/3054
* Rust toolchain upgraded to 2024-03-11 by @adpaco-ws @celinval @zyadh

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.47.0...kani-0.48.0

## [0.47.0]

### What's Changed
* Upgrade toolchain to 2024-02-14 by @zhassan-aws in https://github.com/model-checking/kani/pull/3036

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.46.0...kani-0.47.0

## [0.46.0]

## What's Changed
* `modifies` Clauses for Function Contracts by @JustusAdam in https://github.com/model-checking/kani/pull/2800
* Fix ICEs due to mismatched arguments by @celinval in https://github.com/model-checking/kani/pull/2994. Resolves the following issues:
  * https://github.com/model-checking/kani/issues/2260
  * https://github.com/model-checking/kani/issues/2312
* Enable powf*, exp*, log* intrinsics by @tautschnig in https://github.com/model-checking/kani/pull/2996
* Upgrade Rust toolchain to nightly-2024-01-24 by @celinval @feliperodri @qinheping

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.45.0...kani-0.46.0

## [0.45.0]

## What's Changed
* Upgrade toolchain to nightly-2024-01-17 by @celinval in https://github.com/model-checking/kani/pull/2976

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.44.0...kani-0.45.0

## [0.44.0]

### What's Changed

* Rust toolchain upgraded to `nightly-2024-01-08` by @adpaco-aws @celinval @zhassan-aws

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.43.0...kani-0.44.0

## [0.43.0]

###  What's Changed
* Rust toolchain upgraded to `nightly-2023-12-14` by @tautschnig and @adpaco-aws

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.42.0...kani-0.43.0

## [0.42.0]

### What's Changed

* Build CBMC from source and install as package on non-x86_64 by @bennofs in https://github.com/model-checking/kani/pull/2877 and https://github.com/model-checking/kani/pull/2878
* Emit suggestions and an explanation when CBMC runs out of memory by @JustusAdam in https://github.com/model-checking/kani/pull/2885
* Rust toolchain upgraded to `nightly-2023-11-28` by @celinval

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.41.0...kani-0.42.0

## [0.41.0]

### Breaking Changes

* Set minimum python to 3.7 in docker container and release action by @remi-delmas-3000 in https://github.com/model-checking/kani/pull/2879
* Delete `any_slice` which has been deprecated since Kani 0.38.0. by @zhassan-aws in https://github.com/model-checking/kani/pull/2860

### What's Changed

* Make `cover` const by @jswrenn in https://github.com/model-checking/kani/pull/2867
* Change `expect()` from taking formatted strings to use `unwrap_or_else()` by @matthiaskrgr in https://github.com/model-checking/kani/pull/2865
* Fix setup for `aarch64-unknown-linux-gnu` platform by @adpaco-aws in https://github.com/model-checking/kani/pull/2864
* Do not override `std` library during playback by @celinval in https://github.com/model-checking/kani/pull/2852
* Rust toolchain upgraded to `nightly-2023-11-11` by @zhassan-aws

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.40.0...kani-0.41.0

## [0.40.0]

### What's Changed

* Ease setup in Amazon Linux 2 by @adpaco-aws in https://github.com/model-checking/kani/pull/2833
* Propagate backend options into goto-synthesizer by @qinheping in https://github.com/model-checking/kani/pull/2643
* Update CBMC version to 5.95.1 by @adpaco-aws in https://github.com/model-checking/kani/pull/2844
* Rust toolchain upgraded to `nightly-2023-10-31` by @jaisnan @adpaco-aws

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.39.0...kani-0.40.0

## [0.39.0]

### What's Changed

* Limit --exclude to workspace packages by @tautschnig in https://github.com/model-checking/kani/pull/2808
* Fix panic warning and add arbitrary Duration by @celinval in https://github.com/model-checking/kani/pull/2820
* Update CBMC version to 5.94 by @celinval in https://github.com/model-checking/kani/pull/2821
* Rust toolchain upgraded to `nightly-2023-10-17` by @celinval @tautschnig

**Full Changelog**:
https://github.com/model-checking/kani/compare/kani-0.38.0...kani-0.39.0

## [0.38.0]

### Major Changes

* Deprecate `any_slice` by @zhassan-aws in https://github.com/model-checking/kani/pull/2789

### What's Changed

* Provide better error message for invalid stubs by @JustusAdam in https://github.com/model-checking/kani/pull/2787
* Simple Stubbing with Contracts by @JustusAdam in https://github.com/model-checking/kani/pull/2746
* Avoid mismatch when generating structs that represent scalar data but also include ZSTs by @adpaco-aws in https://github.com/model-checking/kani/pull/2794
* Prevent kani crash during setup for first time by @jaisnan in https://github.com/model-checking/kani/pull/2799
* Create concrete playback temp files in source directory by @tautschnig in https://github.com/model-checking/kani/pull/2804
* Bump CBMC version by @zhassan-aws in https://github.com/model-checking/kani/pull/2796
* Update Rust toolchain to 2023-09-23 by @tautschnig in https://github.com/model-checking/kani/pull/2806

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.37.0...kani-0.38.0

## [0.37.0]

### Major Changes

* Delete obsolete stubs for `Vec` and related options by @zhassan-aws in https://github.com/model-checking/kani/pull/2770
* Add support for the ARM64 Linux platform by @adpaco-aws in https://github.com/model-checking/kani/pull/2757

### What's Changed

* Function Contracts: Support for defining and checking `requires` and `ensures` clauses by @JustusAdam in https://github.com/model-checking/kani/pull/2655
* Force `any_vec` capacity to match length by @celinval in https://github.com/model-checking/kani/pull/2765
* Fix expected value for `pref_align_of` under aarch64/macos by @remi-delmas-3000 in https://github.com/model-checking/kani/pull/2782
* Bump CBMC version to 5.92.0 by @zhassan-aws in https://github.com/model-checking/kani/pull/2771
* Upgrade to Kissat 3.1.1 by @zhassan-aws in https://github.com/model-checking/kani/pull/2756
* Rust toolchain upgraded to `nightly-2023-09-19` by @remi-delmas-3000 @tautschnig

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.36.0...kani-0.37.0

## [0.36.0]

### What's Changed

* Enable `-Z stubbing` and error out instead of ignoring stub by @celinval in https://github.com/model-checking/kani/pull/2678
* Enable concrete playback for failure of UB checks by @zhassan-aws in https://github.com/model-checking/kani/pull/2727
* Bump CBMC version to 5.91.0 by @adpaco-aws in https://github.com/model-checking/kani/pull/2733
* Rust toolchain upgraded to `nightly-2023-09-06` by @celinval @jaisnan @adpaco-aws

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.35.0...kani-0.36.0

## [0.35.0]

### What's Changed

* Add support to `simd_bitmask` by @celinval in https://github.com/model-checking/kani/pull/2677
* Add integer overflow checking for `simd_div` and `simd_rem` by @reisnera in https://github.com/model-checking/kani/pull/2645
* Bump CBMC version by @zhassan-aws in https://github.com/model-checking/kani/pull/2702
* Upgrade Rust toolchain to 2023-08-19 by @zhassan-aws in https://github.com/model-checking/kani/pull/2696

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.34.0...kani-0.35.0

## [0.34.0]

### Breaking Changes
* Change default solver to CaDiCaL by @celinval in https://github.com/model-checking/kani/pull/2557
By default, Kani will now run CBMC with CaDiCaL, since this solver has outperformed Minisat in most of our benchmarks.
User's should still be able to select Minisat (or a different solver) either by using `#[solver]` harness attribute,
or by passing `--solver=<SOLVER>` command line option.

### What's Changed

* Allow specifying the scheduling strategy in #[kani_proof] for async functions by @fzaiser in https://github.com/model-checking/kani/pull/1661
* Support for stubbing out foreign functions by @feliperodri in https://github.com/model-checking/kani/pull/2658
* Coverage reporting without a need for cbmc-viewer by @adpaco-aws in https://github.com/model-checking/kani/pull/2609
* Add support to array-based SIMD by @celinval in https://github.com/model-checking/kani/pull/2633
* Add unchecked/SIMD bitshift checks and disable CBMC flag by @reisnera in https://github.com/model-checking/kani/pull/2630
* Fix codegen of constant byte slices to address spurious verification failures by @zhassan in https://github.com/model-checking/kani/pull/2663
* Bump CBMC to v5.89.0 by @remi-delmas-3000 in https://github.com/model-checking/kani/pull/2662
* Update Rust toolchain to nightly 2023-08-04 by @remi-delmas-3000 in https://github.com/model-checking/kani/pull/2661

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.33.0...kani-0.34.0

## [0.33.0]

### What's Changed
* Add support for sysconf by @feliperodri in https://github.com/model-checking/kani/pull/2557
* Print Kani version by @adpaco-aws in https://github.com/model-checking/kani/pull/2619
* Upgrade Rust toolchain to nightly-2023-07-01 by @qinheping in https://github.com/model-checking/kani/pull/2616
* Bump CBMC version to 5.88.1 by @zhassan-aws in https://github.com/model-checking/kani/pull/2623

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.32.0...kani-0.33.0

## [0.32.0]

### What's Changed

* Add kani::spawn and an executor to the Kani library by @fzaiser in https://github.com/model-checking/kani/pull/1659
* Add "kani" configuration key to enable conditional compilation in build scripts by @celinval in https://github.com/model-checking/kani/pull/2297
* Adds posix_memalign to the list of supported builtins by @feliperodri in https://github.com/model-checking/kani/pull/2601
* Upgrade rust toolchain to nightly-2023-06-20 by @celinval in https://github.com/model-checking/kani/pull/2551
* Update rust toolchain to 2023-06-22 by @celinval in https://github.com/model-checking/kani/pull/2588
* Automatic toolchain upgrade to nightly-2023-06-24 by @github-actions in https://github.com/model-checking/kani/pull/2600
* Bump CBMC version to 5.87.0 by @adpaco-aws in https://github.com/model-checking/kani/pull/2598

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.31.0...kani-0.32.0

## [0.31.0]

### What's Changed
* Add `--exact` flag by @jaisnan in https://github.com/model-checking/kani/pull/2527
* Build the verification libraries using Kani compiler by @celinval in https://github.com/model-checking/kani/pull/2534
* Verify all Kani attributes in all crate items upfront by @celinval in https://github.com/model-checking/kani/pull/2536
* Update README.md - fix link locations for badge images in markdown by @phayes in https://github.com/model-checking/kani/pull/2537
* Bump CBMC version to 5.86.0 by @zhassan-aws in https://github.com/model-checking/kani/pull/2561

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.30.0...kani-0.31.0

## [0.30.0]

### What's Changed
* Remove --harness requirement from stubbing by @celinval in https://github.com/model-checking/kani/pull/2495
* Add target selection for cargo kani by @celinval in https://github.com/model-checking/kani/pull/2507
* Generate Multiple playback harnesses when multiple crashes exist in a single harness. by @YoshikiTakashima in https://github.com/model-checking/kani/pull/2496
* Escape Zero-size types in playback by @YoshikiTakashima in https://github.com/model-checking/kani/pull/2508
* Do not crash when `rustfmt` fails. by @YoshikiTakashima in https://github.com/model-checking/kani/pull/2511
* De-duplicate same input injections for the same harness. by @YoshikiTakashima in https://github.com/model-checking/kani/pull/2513
* Update Cbmc version  by @celinval in https://github.com/model-checking/kani/pull/2512
* Upgrade rust toolchain to 2023-04-30 by @zhassan-aws in https://github.com/model-checking/kani/pull/2456

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.29.0...kani-0.30.0


## [0.29.0]

### Major Changes
* Create a playback command to make it easier to run Kani generated tests ([pull request](https://github.com/model-checking/kani/pull/2464) by @celinval)

### What Else has Changed
* Fix symtab json file removal and reduce regression scope ([pull request](https://github.com/model-checking/kani/pull/2447) by @celinval)
* Fix regression on concrete playback inplace ([pull request](https://github.com/model-checking/kani/pull/2454) by @celinval)
* Fix static variable initialization when they have the same value ([pull request](https://github.com/model-checking/kani/pull/2469) by @celinval)
* Improve assess and regression time ([pull request](https://github.com/model-checking/kani/pull/2478) by @celinval)
* Fix playback with build scripts ([pull request](https://github.com/model-checking/kani/pull/2477) by @celinval)
* Delay printing playback harness until after verification status ([pull request](https://github.com/model-checking/kani/pull/2480) by @YoshikiTakashima)
* Update rust toolchain to 2023-04-29 ([pull request](https://github.com/model-checking/kani/pull/2452) by @zhassan-aws)
* Bump CBMC version to 5.84.0 ([pull request](https://github.com/model-checking/kani/pull/2483) by @tautschn)

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.28.0...kani-0.29.0

## [0.28.0]

### Breaking Changes
* The unstable `--c-lib` option now requires `-Z c-ffi` to enable C-FFI support by @celinval in https://github.com/model-checking/kani/pull/2425

### What's Changed
* Enforce unstable APIs can only be used if the related feature is enabled by @celinval in https://github.com/model-checking/kani/pull/2386
* Get rid of the legacy mode by @celinval in https://github.com/model-checking/kani/pull/2427
* Limit FFI calls by default to explicitly supported ones by @celinval in https://github.com/model-checking/kani/pull/2428
* Fix the order of operands for generator structs by @zhassan-aws in https://github.com/model-checking/kani/pull/2436
* Add a few options to dump the reachability graph (debug only) by @celinval in https://github.com/model-checking/kani/pull/2433
* Perform reachability analysis on a per-harness basis by @celinval in https://github.com/model-checking/kani/pull/2439
* Bump CBMC version to 5.83.0 by @zhassan-aws in https://github.com/model-checking/kani/pull/2441
* Upgrade the toolchain to nightly-2023-04-16  by @celinval in https://github.com/model-checking/kani/pull/2406

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.27.0...kani-0.28.0

## [0.27.0]

### What's Changed

* Allow excluding packages from verification with `--exclude` by @adpaco-aws in https://github.com/model-checking/kani/pull/2399
* Add size_of annotation to help CBMC's allocator by @tautschnig in https://github.com/model-checking/kani/pull/2395
* Implement `kani::Arbitrary` for `Box<T>` by @adpaco-aws in https://github.com/model-checking/kani/pull/2404
* Use optimized overflow operation everywhere by @celinval in https://github.com/model-checking/kani/pull/2405
* Print compilation stats in verbose mode by @celinval in https://github.com/model-checking/kani/pull/2420
* Bump CBMC version to 5.82.0 by @adpaco-aws in https://github.com/model-checking/kani/pull/2417

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.26.0...kani-0.27.0

## [0.26.0]

### What's Changed

* The Kani reference now includes an ["Attributes"](https://model-checking.github.io/kani/reference/attributes.html) section that describes each of the attributes available in Kani ([pull request](https://github.com/model-checking/kani/pull/2359) by @adpaco-aws)
* Users' choice of SAT solver, specified by the `solver` attribute, is now propagated to the loop-contract synthesizer ([pull request](https://github.com/model-checking/kani/pull/2320) by @qinheping)
* Unit tests generated by the concrete playback feature now compile correctly when using `RUSTFLAGS="--cfg=kani"` ([pull request](https://github.com/model-checking/kani/pull/2353) by @jaisnan)
* The Rust toolchain is updated to 2023-02-18 ([pull request](https://github.com/model-checking/kani/pull/2384) by @tautschnig)

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.25.0...kani-0.26.0


## [0.25.0]

### What's Changed

* Add implementation for the `#[kani::should_panic]` attribute by @adpaco-aws in https://github.com/model-checking/kani/pull/2315
* Upgrade Rust toolchain to nightly-2023-02-04 by @tautschnig in https://github.com/model-checking/kani/pull/2324
* Bump CBMC version to 5.80.0 by @zhassan-aws in https://github.com/model-checking/kani/pull/2336

**Full Changelog**: https://github.com/model-checking/kani/compare/kani-0.24.0...kani-0.25.0

## [0.23.0]

### Breaking Changes

- Remove the second parameter in the `kani::any_where` function by @zhassan-aws in #2257
We removed the second parameter in the `kani::any_where` function (`_msg: &'static str`) to make the function more ergonomic to use.
We suggest moving the explanation for why the assumption is introduced into a comment.
For example, the following code:
```rust
    let len: usize = kani::any_where(|x| *x < 5, "Restrict the length to a value less than 5");
```
should be replaced by:
```rust
    // Restrict the length to a value less than 5
    let len: usize = kani::any_where(|x| *x < 5);
```

### Major Changes

- Enable the build cache to avoid recompiling crates that haven't changed, and introduce `--force-build` option to compile all crates from scratch by @celinval in #2232.
