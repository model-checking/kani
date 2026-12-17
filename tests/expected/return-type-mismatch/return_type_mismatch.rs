// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Holes in rustc's type system let a function's body return a value of another type than its
//! signature says. Kani reports such a function as unsupported instead of crashing. Miri reports
//! undefined behavior for both harnesses (an integer used as a reference).

mod builtin_dyn_impl_overlap {
    // The builtin impl of `Assoc` for `dyn Both<A = &'static u32>` overlaps the blanket impl for
    // every `T: Marker` (https://github.com/rust-lang/rust/issues/57893). The next trait solver
    // rejects this program; Kani compiles with the old one.
    trait Assoc {
        type A;
    }
    trait Marker {}
    impl<T: ?Sized + Marker> Assoc for T {
        type A = usize;
    }
    trait Both: Assoc + Marker {}

    fn make<T: ?Sized + Marker>() -> <T as Assoc>::A {
        16
    }

    #[kani::proof]
    fn check() {
        let r: &'static u32 = make::<dyn Both<A = &'static u32>>();
        std::hint::black_box(r);
    }
}

mod item_bounds_prove_themselves {
    // https://github.com/rust-lang/rust/issues/135246
    trait Trait<R>: Sized {
        type Proof: Trait<R, Proof = Self>;
    }
    impl<L, R> Trait<R> for L {
        type Proof
            = R
        where
            L: Trait<R>,
            R: Trait<R, Proof = <L::Proof as Trait<R>>::Proof>;
    }
    fn transmute<L: Trait<R>, R>(r: L) -> <L::Proof as Trait<R>>::Proof {
        r
    }

    #[kani::proof]
    fn check() {
        let r: &'static u32 = transmute::<_, &'static u32>(16usize);
        std::hint::black_box(r);
    }
}
